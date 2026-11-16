package app.homeport

/** Bridge to the Rust core (networking, pairing, encryption). */
object Core {
    init {
        System.loadLibrary("homeport_phone_core")
    }

    @JvmStatic external fun generateKey(): ByteArray
    @JvmStatic external fun create(secret: ByteArray): Long
    @JvmStatic external fun destroy(handle: Long)
    @JvmStatic external fun myId(handle: Long): String

    /** Returns "pcId\npcName"; throws IllegalStateException with a plain-words reason. */
    @JvmStatic external fun pair(handle: Long, code: String, deviceName: String): String

    @JvmStatic external fun connect(
        handle: Long, hostId: String, deviceName: String,
        maxWidth: Int, maxHeight: Int, kbps: Int, fps: Int, hevc: Boolean, cacheDir: String,
    ): Long

    /** A connection only for sending files (Share menu); use sendFile, nextEvent and disconnect on it. */
    @JvmStatic external fun connectFiles(handle: Long, hostId: String): Long

    /** Sends a file; the core takes over `fd`. Returns the transfer id (see Event.Transfer). */
    @JvmStatic external fun sendFile(session: Long, fd: Int, name: String, size: Long): Int
    @JvmStatic external fun clipboard(session: Long, text: String)

    /** Next event (see Event.parse) or null after timeoutMs. */
    @JvmStatic external fun nextEvent(session: Long, timeoutMs: Int): ByteArray?

    @JvmStatic external fun pointerMove(session: Long, dx: Float, dy: Float)
    @JvmStatic external fun pointerTo(session: Long, x: Float, y: Float)
    @JvmStatic external fun button(session: Long, code: Int, pressed: Boolean)
    @JvmStatic external fun scroll(session: Long, dx: Float, dy: Float)
    @JvmStatic external fun key(session: Long, code: Int, pressed: Boolean)
    @JvmStatic external fun text(session: Long, text: String)
    @JvmStatic external fun setQuality(session: Long, kbps: Int, fps: Int)
    @JvmStatic external fun requestKeyframe(session: Long)
    @JvmStatic external fun disconnect(session: Long)

    const val BTN_LEFT = 0x110
    const val BTN_RIGHT = 0x111
    const val BTN_MIDDLE = 0x112

    /** One shared client per app process. */
    @Volatile private var handle = 0L

    @Synchronized
    fun client(store: Store): Long {
        if (handle == 0L) handle = create(store.secretKey())
        return handle
    }
}

sealed class Event {
    data class Frame(val keyframe: Boolean, val ptsUs: Long, val data: ByteArray, val offset: Int) : Event()
    data class VideoFormat(val hevc: Boolean, val width: Int, val height: Int, val fps: Int) : Event()
    data class Notice(val text: String) : Event()
    data class Closed(val reason: String) : Event()
    data class Latency(val rttMs: Int) : Event()
    data class Connected(val hostName: String) : Event()
    data class Clipboard(val text: String) : Event()
    /** A file on its way; `incoming` means PC → phone. */
    data class Transfer(val id: Int, val incoming: Boolean, val name: String, val done: Long, val total: Long) : Event()
    /** When ok: an incoming file's temporary path, or the name the PC saved an outgoing one under. Else the reason. */
    data class TransferDone(val id: Int, val incoming: Boolean, val name: String, val ok: Boolean, val detail: String) : Event()

    companion object {
        private fun u32(b: ByteArray, i: Int) =
            (b[i].toInt() and 0xff) or ((b[i + 1].toInt() and 0xff) shl 8) or
                ((b[i + 2].toInt() and 0xff) shl 16) or ((b[i + 3].toInt() and 0xff) shl 24)

        private fun u64(b: ByteArray, i: Int): Long {
            var v = 0L
            for (k in 7 downTo 0) v = (v shl 8) or (b[i + k].toLong() and 0xff)
            return v
        }

        fun parse(b: ByteArray): Event? = when (b[0].toInt()) {
            1 -> Frame(b[1].toInt() != 0, u64(b, 2), b, 10)
            2 -> VideoFormat(b[1].toInt() == 1, u32(b, 2), u32(b, 6), u32(b, 10))
            3 -> Notice(String(b, 1, b.size - 1))
            4 -> Closed(String(b, 1, b.size - 1))
            5 -> Latency(u32(b, 1))
            6 -> Connected(String(b, 1, b.size - 1))
            7 -> Clipboard(String(b, 1, b.size - 1))
            8 -> Transfer(u32(b, 1), b[5].toInt() != 0, String(b, 22, b.size - 22), u64(b, 6), u64(b, 14))
            9 -> {
                val n = u32(b, 7)
                TransferDone(u32(b, 1), b[5].toInt() != 0, String(b, 11, n), b[6].toInt() != 0, String(b, 11 + n, b.size - 11 - n))
            }
            else -> null
        }
    }
}
