package app.homeport

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.util.Log
import android.view.Surface

/** Hardware video decoding straight onto the screen, tuned for low delay. */
class Decoder(private val surface: Surface) {
    private var codec: MediaCodec? = null
    private val info = MediaCodec.BufferInfo()

    fun configure(hevc: Boolean, width: Int, height: Int, fps: Int) {
        release()
        val mime = if (hevc) MediaFormat.MIMETYPE_VIDEO_HEVC else MediaFormat.MIMETYPE_VIDEO_AVC
        val list = candidates(mime)
        val attempts = buildList {
            for (ci in list) {
                if (isHardware(ci)) {
                    add(Attempt(ci.name, tuned = true, lowLatency = supportsLowLatency(ci, mime)))
                    add(Attempt(ci.name, tuned = false, lowLatency = false))
                } else {
                    add(Attempt(ci.name, tuned = false, lowLatency = false))
                }
            }
            if (isEmpty()) add(Attempt(null, tuned = false, lowLatency = false))
        }
        var lastError: Exception? = null
        for (a in attempts) {
            var c: MediaCodec? = null
            try {
                c = if (a.name != null) MediaCodec.createByCodecName(a.name) else MediaCodec.createDecoderByType(mime)
                val format = makeFormat(mime, width, height, fps, a.tuned, a.lowLatency)
                c.configure(format, surface, null, 0)
                c.start()
                codec = c
                val msg = "decoder ${c.name} for $mime ${width}x$height tuned=${a.tuned} lowLatency=${a.lowLatency}"
                Log.i(TAG, msg)
                DevLog.i("decoder", msg)
                return
            } catch (e: Exception) {
                lastError = e
                val label = a.name ?: "default"
                DevLog.w("decoder", "decoder attempt failed ($label tuned=${a.tuned} lowLatency=${a.lowLatency}): ${e.message}")
                runCatching { c?.release() }
            }
        }
        throw lastError ?: IllegalStateException("No video decoder available for $mime")
    }

    /** Queues one compressed frame and shows any finished pictures. */
    fun decode(data: ByteArray, offset: Int, ptsUs: Long, keyframe: Boolean) {
        val c = codec ?: return
        try {
            val i = c.dequeueInputBuffer(20_000)
            if (i >= 0) {
                val buf = c.getInputBuffer(i)!!
                buf.clear()
                buf.put(data, offset, data.size - offset)
                c.queueInputBuffer(i, 0, data.size - offset, ptsUs, if (keyframe) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
            }
            drain()
        } catch (e: IllegalStateException) {
            Log.w(TAG, "decoder error", e)
        }
    }

    fun drain() {
        val c = codec ?: return
        while (true) {
            val o = try { c.dequeueOutputBuffer(info, 0) } catch (e: IllegalStateException) { return }
            if (o >= 0) c.releaseOutputBuffer(o, true) else break
        }
    }

    fun release() {
        codec?.let {
            try { it.stop() } catch (_: Exception) {}
            it.release()
        }
        codec = null
    }

    companion object {
        private const val TAG = "Homeport"

        private data class Attempt(val name: String?, val tuned: Boolean, val lowLatency: Boolean)

        private fun isHardware(info: MediaCodecInfo): Boolean =
            if (Build.VERSION.SDK_INT >= 29) info.isHardwareAccelerated
            else !info.name.startsWith("OMX.google") && !info.name.startsWith("c2.android")

        private fun supportsLowLatency(info: MediaCodecInfo, mime: String): Boolean =
            if (Build.VERSION.SDK_INT >= 30) {
                runCatching {
                    info.getCapabilitiesForType(mime)
                        .isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
                }.getOrDefault(false)
            } else {
                false
            }

        private fun makeFormat(
            mime: String,
            width: Int,
            height: Int,
            fps: Int,
            tuned: Boolean,
            lowLatency: Boolean,
        ): MediaFormat = MediaFormat.createVideoFormat(mime, width, height).apply {
            if (tuned) {
                if (lowLatency && Build.VERSION.SDK_INT >= 30) setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                setInteger(MediaFormat.KEY_PRIORITY, 0) // real time
                setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
                setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            }
        }

        private fun candidates(mime: String): List<MediaCodecInfo> =
            MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
                .filter { !it.isEncoder && !it.name.endsWith(".secure", ignoreCase = true) && it.supportedTypes.any { t -> t.equals(mime, true) } }
                .sortedBy { if (isHardware(it)) 0 else 1 }

        /** Hardware decoder for this type, or null to let Android choose. */
        fun bestDecoder(mime: String): String? =
            candidates(mime).firstOrNull { isHardware(it) }?.name

        fun hasHardwareHevc() = bestDecoder(MediaFormat.MIMETYPE_VIDEO_HEVC) != null
    }
}
