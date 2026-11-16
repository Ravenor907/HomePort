package app.homeport

import android.media.MediaCodec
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
        val format = MediaFormat.createVideoFormat(mime, width, height).apply {
            if (Build.VERSION.SDK_INT >= 30) setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            setInteger(MediaFormat.KEY_PRIORITY, 0) // real time
            setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
        }
        val name = bestDecoder(mime)
        val c = if (name != null) MediaCodec.createByCodecName(name) else MediaCodec.createDecoderByType(mime)
        c.configure(format, surface, null, 0)
        c.start()
        codec = c
        Log.i(TAG, "decoder ${c.name} for $mime ${width}x$height")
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

        /** Hardware decoder for this type, or null to let Android choose. */
        fun bestDecoder(mime: String): String? =
            MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
                .filter { !it.isEncoder && it.supportedTypes.any { t -> t.equals(mime, true) } }
                .firstOrNull { if (Build.VERSION.SDK_INT >= 29) it.isHardwareAccelerated else !it.name.startsWith("OMX.google") && !it.name.startsWith("c2.android") }
                ?.name

        fun hasHardwareHevc() = bestDecoder(MediaFormat.MIMETYPE_VIDEO_HEVC) != null
    }
}
