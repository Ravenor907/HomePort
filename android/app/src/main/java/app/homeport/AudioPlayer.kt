package app.homeport

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaFormat
import android.util.Log
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Plays the PC's sound: Opus packets from Core.nextAudio, decoded by Android's own
 * Opus decoder, into a low-latency AudioTrack. Runs on its own thread. Sound that
 * would play more than ~120 ms late is dropped, so it never drifts behind the picture.
 * A problem stops the sound only; the session carries on.
 */
class AudioPlayer(private val session: Long, private val sampleRate: Int, private val channels: Int) {
    @Volatile private var running = true
    private val thread = Thread({ run() }, "homeport-audio")

    fun start() = thread.start()

    /** Stops and waits for the thread, so Core.nextAudio is no longer called after this. */
    fun stop() {
        running = false
        thread.interrupt()
        try { thread.join(500) } catch (_: InterruptedException) {}
    }

    private fun run() {
        var codec: MediaCodec? = null
        var track: AudioTrack? = null
        try {
            codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS).apply {
                configure(format(), null, null, 0)
                start()
            }
            val chMask = if (channels == 1) AudioFormat.CHANNEL_OUT_MONO else AudioFormat.CHANNEL_OUT_STEREO
            val min = AudioTrack.getMinBufferSize(sampleRate, chMask, AudioFormat.ENCODING_PCM_16BIT)
            track = AudioTrack.Builder()
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_GAME)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                        .build(),
                )
                .setAudioFormat(
                    AudioFormat.Builder()
                        .setSampleRate(sampleRate)
                        .setChannelMask(chMask)
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .build(),
                )
                .setBufferSizeInBytes(min * 3)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                .build()
            track.play()

            val bytesPerFrame = 2 * channels
            val maxQueued = sampleRate * 120 / 1000 // frames: ~120 ms
            val info = MediaCodec.BufferInfo()
            var written = 0L // frames written to the track
            var pts = 0L
            while (running) {
                val packet = Core.nextAudio(session, 50) ?: continue
                val inIdx = codec.dequeueInputBuffer(10_000)
                if (inIdx >= 0) {
                    val buf = codec.getInputBuffer(inIdx)!!
                    buf.clear()
                    if (packet.size <= buf.capacity()) buf.put(packet)
                    codec.queueInputBuffer(inIdx, 0, buf.position(), pts, 0)
                    pts += 10_000
                }
                while (true) {
                    val outIdx = codec.dequeueOutputBuffer(info, 0)
                    if (outIdx < 0) break
                    if (info.size > 0) {
                        val out = codec.getOutputBuffer(outIdx)!!
                        out.position(info.offset)
                        out.limit(info.offset + info.size)
                        // How much is still waiting to be played; skip this piece if too much.
                        val queued = written - (track.playbackHeadPosition.toLong() and 0xffffffffL)
                        if (queued < maxQueued) {
                            val n = track.write(out, info.size, AudioTrack.WRITE_NON_BLOCKING)
                            if (n > 0) written += n / bytesPerFrame
                        }
                    }
                    codec.releaseOutputBuffer(outIdx, false)
                }
            }
        } catch (e: Exception) {
            if (running) Log.w("Homeport", "PC sound stopped", e)
        } finally {
            try { track?.stop() } catch (_: Exception) {}
            track?.release()
            try { codec?.stop() } catch (_: Exception) {}
            codec?.release()
        }
    }

    /** Opus decoder setup: the identification header and the two timing values Android wants. */
    private fun format(): MediaFormat {
        val head = ByteBuffer.allocate(19).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("OpusHead".toByteArray(Charsets.US_ASCII))
            put(1) // version
            put(channels.toByte())
            putShort(0) // pre-skip: the PC's low-delay mode adds none worth trimming
            putInt(sampleRate)
            putShort(0) // output gain
            put(0) // mapping family: mono or stereo
            flip()
        }
        fun ns(v: Long) = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(v).apply { flip() }
        return MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, sampleRate, channels).apply {
            setByteBuffer("csd-0", head)
            setByteBuffer("csd-1", ns(0))
            setByteBuffer("csd-2", ns(80_000_000))
        }
    }
}
