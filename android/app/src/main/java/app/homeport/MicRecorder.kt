package app.homeport

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaCodec
import android.media.MediaFormat
import android.media.MediaRecorder
import android.os.Build

/**
 * Captures the phone's microphone, compresses it to Opus on Android's own encoder,
 * and sends packets to the PC via Core.sendMic. Uses VOICE_COMMUNICATION where
 * available so the phone's hardware echo canceller removes PC speaker sound.
 */
class MicRecorder(
    private val session: Long,
    private val onStopped: (String?) -> Unit,
) {
    @Volatile private var running = true
    private val thread = Thread({ run() }, "homeport-mic")

    fun start() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            onStopped("Phone microphone pass-through needs Android 10 or newer.")
            return
        }
        thread.start()
    }

    /** Stops recording and optionally notifies the PC; waits briefly so Core.sendMic is done before disconnect. */
    fun stop(notifyPc: Boolean = true) {
        running = false
        thread.interrupt()
        try { thread.join(500) } catch (_: InterruptedException) {}
        if (notifyPc && session != 0L) Core.micStop(session)
    }

    @SuppressLint("MissingPermission") // Checked by SessionActivity before starting.
    private fun openRecord(bufBytes: Int): AudioRecord? {
        for (source in intArrayOf(MediaRecorder.AudioSource.VOICE_COMMUNICATION, MediaRecorder.AudioSource.MIC)) {
            val r = try {
                AudioRecord(
                    source,
                    SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    bufBytes,
                )
            } catch (_: Exception) {
                null
            }
            if (r != null && r.state == AudioRecord.STATE_INITIALIZED) return r
            r?.release()
        }
        return null
    }

    private fun run() {
        var record: AudioRecord? = null
        var codec: MediaCodec? = null
        var failure: String? = null
        try {
            val minBuf = AudioRecord.getMinBufferSize(
                SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
            )
            if (minBuf <= 0) {
                failure = "Couldn't open the phone's microphone."
                return
            }
            val frameBytes = SAMPLE_RATE * 20 / 1000 * 2 // 20 ms mono 16-bit PCM = 1920 bytes
            record = openRecord(maxOf(minBuf * 2, frameBytes * 4))
            if (record == null) {
                failure = "Couldn't open the phone's microphone."
                return
            }
            val fmt = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, SAMPLE_RATE, 1).apply {
                setInteger(MediaFormat.KEY_BIT_RATE, 32_000)
                setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, frameBytes * 2)
            }
            codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS).apply {
                configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                start()
            }
            record.startRecording()
            if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                failure = "Another app is holding the phone's microphone."
                return
            }
            Core.micStart(session, SAMPLE_RATE, 1)
            DevLog.i("mic", "microphone pass-through started")

            val pcm = ByteArray(frameBytes)
            val info = MediaCodec.BufferInfo()
            var ptsUs = 0L
            while (running) {
                val read = record.read(pcm, 0, pcm.size)
                if (read <= 0) continue
                val inIdx = codec.dequeueInputBuffer(10_000)
                if (inIdx >= 0) {
                    val inBuf = codec.getInputBuffer(inIdx)!!
                    inBuf.clear()
                    val n = minOf(read, inBuf.capacity())
                    inBuf.put(pcm, 0, n)
                    codec.queueInputBuffer(inIdx, 0, n, ptsUs, 0)
                    ptsUs += n * 1_000_000L / (SAMPLE_RATE * 2)
                }
                while (running) {
                    val outIdx = codec.dequeueOutputBuffer(info, 0)
                    if (outIdx < 0) break
                    if (info.size > 0 && (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                        val outBuf = codec.getOutputBuffer(outIdx)!!
                        outBuf.position(info.offset)
                        outBuf.limit(info.offset + info.size)
                        val pkt = ByteArray(info.size)
                        outBuf.get(pkt)
                        Core.sendMic(session, pkt)
                    }
                    codec.releaseOutputBuffer(outIdx, false)
                }
            }
        } catch (e: Exception) {
            if (running) {
                DevLog.w("mic", "microphone stopped: ${e.message}")
                failure = "The phone's microphone stopped."
            }
        } finally {
            try { record?.stop() } catch (_: Exception) {}
            record?.release()
            try { codec?.stop() } catch (_: Exception) {}
            codec?.release()
            if (running) onStopped(failure)
        }
    }

    companion object {
        const val SAMPLE_RATE = 48_000
    }
}
