/* Virtual microphone source on PipeWire: exposes "Phone Microphone (Homeport)"
 * (48 kHz mono S16_LE) to apps on the PC while the phone sends microphone audio.
 *
 * When closed (or if Homeport exits), PipeWire removes the microphone source at once.
 */
#include <pthread.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <pipewire/pipewire.h>
#include <spa/param/audio/format-utils.h>
#include <spa/pod/builder.h>

/* Ring capacity (200 ms at 48 kHz); queued audio is capped at 120 ms so voice never lags. */
#define HP_MIC_RING_CAP 9600
#define HP_MIC_MAX_QUEUED 5760

struct hp_mic {
	struct pw_thread_loop *loop;
	struct pw_context *context;
	struct pw_core *core;
	struct pw_stream *stream;
	struct spa_hook stream_listener;
	pthread_mutex_t lock;
	int lock_init;
	int16_t ring[HP_MIC_RING_CAP];
	uint32_t read_pos;
	uint32_t used;
};

void hp_mic_stop(struct hp_mic *m);

static void on_process(void *userdata)
{
	struct hp_mic *m = userdata;
	struct pw_buffer *b = pw_stream_dequeue_buffer(m->stream);
	if (b == NULL)
		return;

	struct spa_buffer *buf = b->buffer;
	int16_t *dst = buf->datas[0].data;
	if (dst == NULL) {
		pw_stream_queue_buffer(m->stream, b);
		return;
	}

	uint32_t max_frames = buf->datas[0].maxsize / sizeof(int16_t);
	uint32_t want = b->requested ? (uint32_t)b->requested : 480;
	if (want == 0 || want > max_frames)
		want = max_frames;

	pthread_mutex_lock(&m->lock);
	uint32_t avail = m->used < want ? m->used : want;
	for (uint32_t i = 0; i < avail; i++) {
		dst[i] = m->ring[m->read_pos];
		m->read_pos = (m->read_pos + 1) % HP_MIC_RING_CAP;
	}
	m->used -= avail;
	pthread_mutex_unlock(&m->lock);

	if (avail < want)
		memset(dst + avail, 0, (want - avail) * sizeof(int16_t));

	buf->datas[0].chunk->offset = 0;
	buf->datas[0].chunk->stride = sizeof(int16_t);
	buf->datas[0].chunk->size = want * sizeof(int16_t);
	pw_stream_queue_buffer(m->stream, b);
}

static const struct pw_stream_events stream_events = {
	PW_VERSION_STREAM_EVENTS,
	.process = on_process,
};

struct hp_mic *hp_mic_start(const char *node_name, const char *description)
{
	pw_init(NULL, NULL);
	struct hp_mic *m = calloc(1, sizeof(*m));
	if (m == NULL)
		return NULL;
	if (pthread_mutex_init(&m->lock, NULL) != 0) {
		free(m);
		return NULL;
	}
	m->lock_init = 1;

	m->loop = pw_thread_loop_new("homeport-mic", NULL);
	if (m->loop == NULL)
		goto error;
	m->context = pw_context_new(pw_thread_loop_get_loop(m->loop), NULL, 0);
	if (m->context == NULL)
		goto error;
	if (pw_thread_loop_start(m->loop) < 0)
		goto error;

	pw_thread_loop_lock(m->loop);
	m->core = pw_context_connect(m->context,
		pw_properties_new(PW_KEY_MEDIA_CATEGORY, "Manager", NULL), 0);
	if (m->core == NULL) {
		pw_thread_loop_unlock(m->loop);
		goto error;
	}

	struct pw_properties *props = pw_properties_new(
		PW_KEY_MEDIA_TYPE, "Audio",
		PW_KEY_MEDIA_CATEGORY, "Source",
		PW_KEY_MEDIA_CLASS, "Audio/Source",
		PW_KEY_MEDIA_ROLE, "Communication",
		PW_KEY_NODE_NAME, node_name,
		PW_KEY_NODE_DESCRIPTION, description,
		NULL);
	m->stream = pw_stream_new(m->core, "Homeport Mic", props);
	if (m->stream == NULL) {
		pw_thread_loop_unlock(m->loop);
		goto error;
	}
	pw_stream_add_listener(m->stream, &m->stream_listener, &stream_events, m);

	uint8_t pod_buf[512];
	struct spa_pod_builder pb = SPA_POD_BUILDER_INIT(pod_buf, sizeof(pod_buf));
	struct spa_audio_info_raw info = SPA_AUDIO_INFO_RAW_INIT(
		.format = SPA_AUDIO_FORMAT_S16_LE,
		.rate = 48000,
		.channels = 1,
		.position = { SPA_AUDIO_CHANNEL_MONO });
	const struct spa_pod *params[1];
	params[0] = spa_format_audio_raw_build(&pb, SPA_PARAM_EnumFormat, &info);

	/* Passive Audio/Source node (no AUTOCONNECT, so it never routes to speakers). */
	int res = pw_stream_connect(m->stream, PW_DIRECTION_OUTPUT, PW_ID_ANY,
		PW_STREAM_FLAG_MAP_BUFFERS | PW_STREAM_FLAG_RT_PROCESS, params, 1);
	pw_thread_loop_unlock(m->loop);
	if (res < 0)
		goto error;
	return m;

error:
	hp_mic_stop(m);
	return NULL;
}

void hp_mic_write(struct hp_mic *m, const int16_t *pcm, uint32_t frames)
{
	if (m == NULL || pcm == NULL || frames == 0)
		return;
	if (frames > HP_MIC_MAX_QUEUED) {
		pcm += (frames - HP_MIC_MAX_QUEUED);
		frames = HP_MIC_MAX_QUEUED;
	}
	pthread_mutex_lock(&m->lock);
	if (m->used + frames > HP_MIC_MAX_QUEUED) {
		uint32_t drop = (m->used + frames) - HP_MIC_MAX_QUEUED;
		m->read_pos = (m->read_pos + drop) % HP_MIC_RING_CAP;
		m->used -= drop;
	}
	uint32_t write_pos = (m->read_pos + m->used) % HP_MIC_RING_CAP;
	for (uint32_t i = 0; i < frames; i++) {
		m->ring[write_pos] = pcm[i];
		write_pos = (write_pos + 1) % HP_MIC_RING_CAP;
	}
	m->used += frames;
	pthread_mutex_unlock(&m->lock);
}

void hp_mic_stop(struct hp_mic *m)
{
	if (m == NULL)
		return;
	if (m->loop)
		pw_thread_loop_lock(m->loop);
	if (m->stream) {
		spa_hook_remove(&m->stream_listener);
		pw_stream_destroy(m->stream);
	}
	if (m->core)
		pw_core_disconnect(m->core);
	if (m->loop) {
		pw_thread_loop_unlock(m->loop);
		pw_thread_loop_stop(m->loop);
	}
	if (m->context)
		pw_context_destroy(m->context);
	if (m->loop)
		pw_thread_loop_destroy(m->loop);
	if (m->lock_init)
		pthread_mutex_destroy(&m->lock);
	free(m);
}
