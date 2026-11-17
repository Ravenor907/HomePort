/* Screen capture straight from PipeWire: the picture and, separately, the mouse
 * pointer (its position and look), which KDE sends as metadata when the portal
 * session asked for the "metadata" cursor mode.
 *
 * Kept in C because PipeWire's format negotiation is built from inline C
 * helpers; the Rust side (capture.rs) gets plain callbacks. Every callback runs
 * on PipeWire's own thread and must return quickly.
 */
#include <errno.h>
#include <fcntl.h>
#include <malloc.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <pipewire/pipewire.h>
#include <spa/buffer/meta.h>
#include <spa/param/video/format-utils.h>
#include <spa/pod/builder.h>
#include <spa/utils/result.h>

/* Picture formats handed to Rust (ffmpeg names in capture.rs). */
enum { HP_BGRX = 0, HP_BGRA = 1, HP_RGBX = 2, HP_RGBA = 3 };

struct hp_callbacks {
	void *ud;
	/* A whole picture: `w`×`h` pixels of 4 bytes, rows `stride` bytes apart. */
	void (*frame)(void *ud, const uint8_t *data, uint32_t w, uint32_t h, uint32_t stride, uint32_t format);
	/* The pointer's tip moved to (x, y) picture pixels; on_screen = 0 when it
	 * is on another screen. */
	void (*cursor)(void *ud, int32_t x, int32_t y, int on_screen);
	/* The pointer's look: RGBA pixels (straight alpha), or w = h = 0 when it is hidden. */
	void (*shape)(void *ud, const uint8_t *rgba, uint32_t w, uint32_t h, int32_t hot_x, int32_t hot_y);
	/* The picture size, known before any picture or pointer arrives. */
	void (*size)(void *ud, uint32_t w, uint32_t h, uint32_t format);
	/* The stream stopped for good. */
	void (*failed)(void *ud, const char *why);
};

struct hp_capture {
	struct pw_thread_loop *loop;
	struct pw_context *context;
	struct pw_core *core;
	struct spa_hook core_listener;
	struct pw_stream *stream;
	struct spa_hook stream_listener;
	struct hp_callbacks cb;
	struct spa_video_info_raw info;
	uint32_t format;
	int have_format;
	uint8_t *rgba; /* scratch for pointer pictures */
	size_t rgba_len;
};

#define CURSOR_META_SIZE(w, h) \
	(sizeof(struct spa_meta_cursor) + sizeof(struct spa_meta_bitmap) + (w) * (h) * 4)

static void fail(struct hp_capture *c, const char *why)
{
	if (c->cb.failed)
		c->cb.failed(c->cb.ud, why);
}

/* Converts and sends the pointer picture in `bm`, which lies inside `size`
 * bytes starting at `base`. Anything that doesn't fit is ignored. */
static void handle_bitmap(struct hp_capture *c, struct spa_meta_cursor *mc, const uint8_t *base, uint64_t size)
{
	uint64_t at = mc->bitmap_offset;
	if (at < sizeof(*mc) || at + sizeof(struct spa_meta_bitmap) > size)
		return;
	struct spa_meta_bitmap *bm = SPA_PTROFF(mc, at, struct spa_meta_bitmap);
	if (!spa_meta_bitmap_is_valid(bm))
		return; /* no new picture */
	uint32_t w = bm->size.width, h = bm->size.height;
	if (bm->offset < sizeof(*bm) || w == 0 || h == 0) {
		c->cb.shape(c->cb.ud, NULL, 0, 0, 0, 0); /* hidden */
		return;
	}
	int64_t stride = bm->stride ? bm->stride : (int64_t)w * 4;
	if (w > 1024 || h > 1024 || stride < (int64_t)w * 4 ||
	    at + bm->offset + (uint64_t)stride * (h - 1) + (uint64_t)w * 4 > size)
		return;
	/* Byte positions of R, G, B, A in each source pixel. */
	int r, g, b, a;
	switch (bm->format) {
	case SPA_VIDEO_FORMAT_RGBA: r = 0; g = 1; b = 2; a = 3; break;
	case SPA_VIDEO_FORMAT_BGRA: r = 2; g = 1; b = 0; a = 3; break;
	case SPA_VIDEO_FORMAT_ARGB: r = 1; g = 2; b = 3; a = 0; break;
	case SPA_VIDEO_FORMAT_ABGR: r = 3; g = 2; b = 1; a = 0; break;
	default: return; /* a format we don't know: keep the last picture */
	}
	size_t need = (size_t)w * h * 4;
	if (need > c->rgba_len) {
		uint8_t *n = realloc(c->rgba, need);
		if (n == NULL)
			return;
		c->rgba = n;
		c->rgba_len = need;
	}
	const uint8_t *src = base + at + bm->offset;
	for (uint32_t y = 0; y < h; y++) {
		const uint8_t *s = src + (uint64_t)y * stride;
		uint8_t *d = c->rgba + (size_t)y * w * 4;
		for (uint32_t x = 0; x < w; x++, s += 4, d += 4) {
			d[0] = s[r]; d[1] = s[g]; d[2] = s[b]; d[3] = s[a];
		}
	}
	c->cb.shape(c->cb.ud, c->rgba, w, h, mc->hotspot.x, mc->hotspot.y);
}

static void handle_cursor(struct hp_capture *c, struct spa_buffer *buf)
{
	struct spa_meta *m = spa_buffer_find_meta(buf, SPA_META_Cursor);
	if (m == NULL || m->data == NULL || m->size < sizeof(struct spa_meta_cursor))
		return;
	struct spa_meta_cursor *mc = m->data;
	if (!spa_meta_cursor_is_valid(mc)) {
		/* KDE sends this while the pointer is on another screen. */
		c->cb.cursor(c->cb.ud, 0, 0, 0);
		return;
	}
	handle_bitmap(c, mc, m->data, m->size);
	c->cb.cursor(c->cb.ud, mc->position.x, mc->position.y, 1);
}

static int has_picture(struct spa_buffer *buf)
{
	struct spa_meta_header *h = spa_buffer_find_meta_data(buf, SPA_META_Header, sizeof(*h));
	if (h && (h->flags & SPA_META_HEADER_FLAG_CORRUPTED))
		return 0;
	if (buf->n_datas < 1)
		return 0;
	struct spa_data *d = &buf->datas[0];
	return d->data != NULL && d->chunk != NULL && d->chunk->size > 0 &&
	       !(d->chunk->flags & SPA_CHUNK_FLAG_CORRUPTED);
}

static void on_process(void *data)
{
	struct hp_capture *c = data;
	struct pw_buffer *b, *pic = NULL;
	/* Take everything waiting: every pointer update counts, but only the newest picture. */
	while ((b = pw_stream_dequeue_buffer(c->stream)) != NULL) {
		handle_cursor(c, b->buffer);
		if (has_picture(b->buffer)) {
			if (pic)
				pw_stream_queue_buffer(c->stream, pic);
			pic = b;
		} else {
			pw_stream_queue_buffer(c->stream, b);
		}
	}
	if (pic == NULL)
		return;
	if (c->have_format) {
		struct spa_data *d = &pic->buffer->datas[0];
		uint32_t w = c->info.size.width, h = c->info.size.height;
		uint32_t stride = d->chunk->stride > 0 ? (uint32_t)d->chunk->stride : w * 4;
		uint32_t off = d->chunk->offset % (d->maxsize ? d->maxsize : 1);
		if ((uint64_t)off + (uint64_t)stride * (h - 1) + (uint64_t)w * 4 <= d->maxsize)
			c->cb.frame(c->cb.ud, SPA_PTROFF(d->data, off, uint8_t), w, h, stride, c->format);
	}
	pw_stream_queue_buffer(c->stream, pic);
}

static void on_param_changed(void *data, uint32_t id, const struct spa_pod *param)
{
	struct hp_capture *c = data;
	if (param == NULL || id != SPA_PARAM_Format)
		return;
	uint32_t media_type, media_subtype;
	if (spa_format_parse(param, &media_type, &media_subtype) < 0 ||
	    media_type != SPA_MEDIA_TYPE_video || media_subtype != SPA_MEDIA_SUBTYPE_raw)
		return;
	memset(&c->info, 0, sizeof(c->info));
	if (spa_format_video_raw_parse(param, &c->info) < 0)
		return;
	switch (c->info.format) {
	case SPA_VIDEO_FORMAT_BGRx: c->format = HP_BGRX; break;
	case SPA_VIDEO_FORMAT_BGRA: c->format = HP_BGRA; break;
	case SPA_VIDEO_FORMAT_RGBx: c->format = HP_RGBX; break;
	case SPA_VIDEO_FORMAT_RGBA: c->format = HP_RGBA; break;
	default:
		fail(c, "the screen came in a picture format Homeport doesn't know");
		return;
	}
	c->have_format = 1;
	c->cb.size(c->cb.ud, c->info.size.width, c->info.size.height, c->format);

	uint8_t buffer[1024];
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(buffer, sizeof(buffer));
	const struct spa_pod *params[3];
	params[0] = spa_pod_builder_add_object(&b,
		SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers,
		SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int((1 << SPA_DATA_MemPtr) | (1 << SPA_DATA_MemFd)));
	params[1] = spa_pod_builder_add_object(&b,
		SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
		SPA_PARAM_META_type, SPA_POD_Id(SPA_META_Header),
		SPA_PARAM_META_size, SPA_POD_Int(sizeof(struct spa_meta_header)));
	params[2] = spa_pod_builder_add_object(&b,
		SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
		SPA_PARAM_META_type, SPA_POD_Id(SPA_META_Cursor),
		SPA_PARAM_META_size, SPA_POD_CHOICE_RANGE_Int(
			CURSOR_META_SIZE(256, 256), CURSOR_META_SIZE(1, 1), CURSOR_META_SIZE(1024, 1024)));
	pw_stream_update_params(c->stream, params, 3);
}

static void on_state_changed(void *data, enum pw_stream_state old, enum pw_stream_state state, const char *error)
{
	struct hp_capture *c = data;
	(void)old;
	if (state == PW_STREAM_STATE_ERROR)
		fail(c, error ? error : "the screen stream stopped");
	else if (state == PW_STREAM_STATE_UNCONNECTED)
		fail(c, "the screen stream was disconnected");
}

static const struct pw_stream_events stream_events = {
	PW_VERSION_STREAM_EVENTS,
	.state_changed = on_state_changed,
	.param_changed = on_param_changed,
	.process = on_process,
};

static void on_core_error(void *data, uint32_t id, int seq, int res, const char *message)
{
	struct hp_capture *c = data;
	(void)seq;
	if (id == PW_ID_CORE && res == -EPIPE)
		fail(c, message ? message : "the screen connection closed");
}

static const struct pw_core_events core_events = {
	PW_VERSION_CORE_EVENTS,
	.error = on_core_error,
};

void hp_capture_stop(struct hp_capture *c);

/* Starts capturing node `node_id` over the portal's connection `fd` (which is
 * duplicated, so the caller keeps its own). With `fd` < 0 it connects to
 * PipeWire itself and captures the node named `target` (Game Mode: gamescope's
 * picture). Returns NULL on failure. */
struct hp_capture *hp_capture_start(int fd, uint32_t node_id, const char *target, uint32_t fps,
				    const struct hp_callbacks *cb)
{
	/* Pictures are large (15 MB at 1440p) and every video restart allocates
	 * new ones. glibc otherwise starts keeping such blocks in its heap after
	 * the first is freed, and the program grew by ~100 MB per session in
	 * tests. A fixed threshold returns them to the system. */
	mallopt(M_MMAP_THRESHOLD, 1 << 20);
	pw_init(NULL, NULL);
	struct hp_capture *c = calloc(1, sizeof(*c));
	if (c == NULL)
		return NULL;
	c->cb = *cb;
	c->loop = pw_thread_loop_new("homeport-capture", NULL);
	if (c->loop == NULL)
		goto error;
	c->context = pw_context_new(pw_thread_loop_get_loop(c->loop), NULL, 0);
	if (c->context == NULL)
		goto error;
	if (pw_thread_loop_start(c->loop) < 0)
		goto error;

	pw_thread_loop_lock(c->loop);
	if (fd >= 0) {
		int own = fcntl(fd, F_DUPFD_CLOEXEC, 3);
		if (own < 0) {
			pw_thread_loop_unlock(c->loop);
			goto error;
		}
		c->core = pw_context_connect_fd(c->context, own, NULL, 0);
	} else {
		/* In the Flatpak only "managers" may use other programs' streams. */
		c->core = pw_context_connect(c->context,
			pw_properties_new(PW_KEY_MEDIA_CATEGORY, "Manager", NULL), 0);
	}
	if (c->core == NULL) {
		pw_thread_loop_unlock(c->loop);
		goto error;
	}
	pw_core_add_listener(c->core, &c->core_listener, &core_events, c);
	struct pw_properties *props = pw_properties_new(PW_KEY_MEDIA_TYPE, "Video",
				  PW_KEY_MEDIA_CATEGORY, "Capture",
				  PW_KEY_MEDIA_ROLE, "Screen", NULL);
	if (target != NULL)
		pw_properties_set(props, PW_KEY_TARGET_OBJECT, target);
	c->stream = pw_stream_new(c->core, "Homeport", props);
	if (c->stream == NULL) {
		pw_thread_loop_unlock(c->loop);
		goto error;
	}
	pw_stream_add_listener(c->stream, &c->stream_listener, &stream_events, c);

	uint8_t buffer[1024];
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(buffer, sizeof(buffer));
	const struct spa_pod *params[1];
	params[0] = spa_pod_builder_add_object(&b,
		SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat,
		SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video),
		SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw),
		SPA_FORMAT_VIDEO_format, SPA_POD_CHOICE_ENUM_Id(5,
			SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRA,
			SPA_VIDEO_FORMAT_RGBx, SPA_VIDEO_FORMAT_RGBA),
		SPA_FORMAT_VIDEO_size, SPA_POD_CHOICE_RANGE_Rectangle(
			&SPA_RECTANGLE(1920, 1080), &SPA_RECTANGLE(1, 1), &SPA_RECTANGLE(16384, 16384)),
		SPA_FORMAT_VIDEO_framerate, SPA_POD_CHOICE_RANGE_Fraction(
			&SPA_FRACTION(fps, 1), &SPA_FRACTION(0, 1), &SPA_FRACTION(1000, 1)));
	int res = pw_stream_connect(c->stream, PW_DIRECTION_INPUT, target != NULL ? PW_ID_ANY : node_id,
		PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS, params, 1);
	pw_thread_loop_unlock(c->loop);
	if (res < 0)
		goto error;
	return c;

error:
	hp_capture_stop(c);
	return NULL;
}

/* Stops capturing; no callback runs after this returns. */
void hp_capture_stop(struct hp_capture *c)
{
	if (c == NULL)
		return;
	if (c->loop)
		pw_thread_loop_lock(c->loop);
	if (c->stream) {
		spa_hook_remove(&c->stream_listener);
		pw_stream_destroy(c->stream);
	}
	if (c->core) {
		spa_hook_remove(&c->core_listener);
		pw_core_disconnect(c->core);
	}
	if (c->loop) {
		pw_thread_loop_unlock(c->loop);
		pw_thread_loop_stop(c->loop);
	}
	if (c->context)
		pw_context_destroy(c->context);
	if (c->loop)
		pw_thread_loop_destroy(c->loop);
	free(c->rgba);
	free(c);
}
