// The viewer's video decoder, with ffmpeg's libraries (libavcodec, libavutil,
// libswscale) inside the app: each compressed picture goes in whole and comes
// out at once as RGBA. Only calls that exist in ffmpeg 6.1, 7.1 and 8.0.
// The Rust side is video.rs.

#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext.h>
#include <libavutil/log.h>
#include <libavutil/pixdesc.h>
#include <libswscale/swscale.h>
#include <stdint.h>
#include <string.h>

// hp_decode's answer when the graphics card did not take the stream (video.rs
// has the same number). No other answer is above 1.
#define HP_NOT_ON_CARD 2

// The largest picture taken, in pixels.
#define HP_MAX_PIXELS (8192 * 4320)

typedef struct hp_ctx {
    AVCodecContext *avc;
    AVPacket *pkt;
    AVFrame *next;      // receives from the decoder
    AVFrame *frame;     // the newest decoded picture
    AVFrame *sw;        // a graphics card picture copied back
    AVBufferRef *device;
    int width, height;  // of the RGBA picture wanted
    // The converter, and what it was made for.
    struct SwsContext *sws;
    int src_width, src_height, src_format, src_range, src_space;
} hp_ctx;

void hp_close(hp_ctx *c) {
    if (!c)
        return;
    sws_freeContext(c->sws);
    av_frame_free(&c->next);
    av_frame_free(&c->frame);
    av_frame_free(&c->sw);
    av_packet_free(&c->pkt);
    avcodec_free_context(&c->avc);
    av_buffer_unref(&c->device);
    av_free(c);
}

// The graphics card's format if the decoder offers it, otherwise the first
// processor format (so a card that fails falls back).
static enum AVPixelFormat pick_format(AVCodecContext *avc, const enum AVPixelFormat *list) {
    (void)avc;
    for (const enum AVPixelFormat *f = list; *f != AV_PIX_FMT_NONE; f++)
        if (*f == AV_PIX_FMT_VAAPI)
            return *f;
    for (const enum AVPixelFormat *f = list; *f != AV_PIX_FMT_NONE; f++) {
        const AVPixFmtDescriptor *d = av_pix_fmt_desc_get(*f);
        if (d && !(d->flags & AV_PIX_FMT_FLAG_HWACCEL))
            return *f;
    }
    return AV_PIX_FMT_NONE;
}

// hevc: 0 for H.264, 1 for HEVC. render_node: the graphics card to decode on,
// or NULL for the processor. Returns NULL if that doesn't work here.
hp_ctx *hp_open(int hevc, const char *render_node, int width, int height) {
    av_log_set_level(AV_LOG_ERROR);
    const AVCodec *codec = avcodec_find_decoder(hevc ? AV_CODEC_ID_HEVC : AV_CODEC_ID_H264);
    if (!codec)
        return NULL;
    hp_ctx *c = av_mallocz(sizeof(*c));
    if (!c)
        return NULL;
    c->width = width;
    c->height = height;
    c->avc = avcodec_alloc_context3(codec);
    c->pkt = av_packet_alloc();
    c->next = av_frame_alloc();
    c->frame = av_frame_alloc();
    c->sw = av_frame_alloc();
    if (!c->avc || !c->pkt || !c->next || !c->frame || !c->sw)
        goto fail;
    c->avc->flags |= AV_CODEC_FLAG_LOW_DELAY;
    // Whatever size the stream says it is.
    c->avc->max_pixels = HP_MAX_PIXELS;
    if (render_node) {
        if (av_hwdevice_ctx_create(&c->device, AV_HWDEVICE_TYPE_VAAPI, render_node, NULL, 0) < 0)
            goto fail;
        c->avc->hw_device_ctx = av_buffer_ref(c->device);
        if (!c->avc->hw_device_ctx)
            goto fail;
        c->avc->get_format = pick_format;
        c->avc->thread_count = 1;
    } else {
        // Slice threads only: frame threads hold pictures back.
        c->avc->thread_count = 4;
        c->avc->thread_type = FF_THREAD_SLICE;
    }
    if (avcodec_open2(c->avc, codec, NULL) < 0)
        goto fail;
    return c;
fail:
    hp_close(c);
    return NULL;
}

// The decoded picture as RGBA into out_rgba. The PC side tags no colour space:
// BT.601 limited range then, as the ffmpeg program converted it.
static int to_rgba(hp_ctx *c, const AVFrame *f, uint8_t *out_rgba, int out_stride) {
    // A compressor that works in whole blocks may leave its padding in, below
    // and to the right, without saying so (the AMD card's HEVC: 1080 lines come
    // as 1088). Less than a block too much is cut off, not squeezed in.
    int width = f->width >= c->width && f->width - c->width < 64 ? c->width : f->width;
    int height = f->height >= c->height && f->height - c->height < 64 ? c->height : f->height;
    int range = f->color_range == AVCOL_RANGE_JPEG;
    // The numbers of AVColorSpace are swscale's; "unspecified" gives BT.601.
    int space = f->colorspace;
    if (!c->sws || c->src_width != width || c->src_height != height || c->src_format != f->format ||
        c->src_range != range || c->src_space != space) {
        sws_freeContext(c->sws);
        c->sws = sws_getContext(width, height, f->format, c->width, c->height, AV_PIX_FMT_RGBA,
                                SWS_BICUBIC, NULL, NULL, NULL);
        if (!c->sws)
            return AVERROR(EINVAL);
        sws_setColorspaceDetails(c->sws, sws_getCoefficients(space), range, sws_getCoefficients(SWS_CS_ITU601), 1,
                                 0, 1 << 16, 1 << 16);
        c->src_width = width;
        c->src_height = height;
        c->src_format = f->format;
        c->src_range = range;
        c->src_space = space;
    }
    uint8_t *dst[4] = {out_rgba, NULL, NULL, NULL};
    int dst_stride[4] = {out_stride, 0, 0, 0};
    int lines = sws_scale(c->sws, (const uint8_t *const *)f->data, f->linesize, 0, height, dst, dst_stride);
    return lines > 0 ? 1 : AVERROR_EXTERNAL;
}

// One whole compressed picture in. Returns 1 with a picture in out_rgba (the
// newest, if several came), 0 for none yet, HP_NOT_ON_CARD if opened on a
// graphics card that did not take it, negative for an error.
int hp_decode(hp_ctx *c, const uint8_t *data, int len, uint8_t *out_rgba, int out_stride) {
    if (len <= 0)
        return 0;
    // (A packet of its own has the zeroed padding the decoders read into.)
    int r = av_new_packet(c->pkt, len);
    if (r < 0)
        return r;
    memcpy(c->pkt->data, data, (size_t)len);
    r = avcodec_send_packet(c->avc, c->pkt);
    av_packet_unref(c->pkt);
    if (r < 0)
        return r;
    int got = 0;
    while ((r = avcodec_receive_frame(c->avc, c->next)) >= 0) {
        av_frame_unref(c->frame);
        av_frame_move_ref(c->frame, c->next);
        got = 1;
    }
    // (An error after a picture is dropped: the picture is shown.)
    if (!got)
        return r == AVERROR(EAGAIN) || r == AVERROR_EOF ? 0 : r;
    const AVFrame *picture = c->frame;
    if (c->device) {
        // The card didn't take it (ffmpeg went on with the processor): say so,
        // and the caller opens the processor's decoder with its own threads.
        if (c->frame->format != AV_PIX_FMT_VAAPI) {
            av_frame_unref(c->frame);
            return HP_NOT_ON_CARD;
        }
        av_frame_unref(c->sw);
        r = av_hwframe_transfer_data(c->sw, c->frame, 0);
        if (r >= 0) {
            c->sw->colorspace = c->frame->colorspace;
            c->sw->color_range = c->frame->color_range;
        }
        // The card's picture goes back to its pool.
        av_frame_unref(c->frame);
        if (r < 0)
            return r;
        picture = c->sw;
    }
    return to_rgba(c, picture, out_rgba, out_stride);
}
