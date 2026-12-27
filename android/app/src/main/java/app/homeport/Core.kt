package app.homeport

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities

/** Bridge to the Rust core (networking, pairing, encryption). */
object Core {
    init {
        System.loadLibrary("homeport_phone_core")
    }

    /** Starts the Rust core's developer log in `dir` (core.log). Safe to call twice. */
    @JvmStatic external fun initLog(dir: String)
    @JvmStatic external fun generateKey(): ByteArray
    @JvmStatic external fun create(secret: ByteArray): Long
    @JvmStatic external fun myId(handle: Long): String

    /** Remembers where a PC is (from `remoteAddrs`), so the next connect goes straight there. */
    @JvmStatic external fun seedAddrs(handle: Long, hostId: String, addrs: String)

    /** Where a PC is right after connecting ("ip:host:port" / "relay:url", comma-separated); empty when unknown. */
    @JvmStatic external fun remoteAddrs(handle: Long, hostId: String): String

    /** Returns "id\nname\nkind" (kind: "pc" or "helper"); throws IllegalStateException with a plain-words reason. */
    @JvmStatic external fun pair(handle: Long, code: String, deviceName: String): String

    /** Asks a wake helper to wake a PC (`macs` comma-separated). Returns the helper's name; throws with the reason. */
    @JvmStatic external fun wakeVia(handle: Long, helperId: String, pcName: String, macs: String): String

    /** A wake helper's status: lines "name", "version", "up seconds", "wakes", then "time\ttext" log lines. Throws if unreachable. */
    @JvmStatic external fun helperStatus(handle: Long, helperId: String): String

    /** The PC's quick actions as "id\tlabel" lines (empty: none set up). Throws with the reason. */
    @JvmStatic external fun pcActions(handle: Long, hostId: String): String

    /** Runs one PC quick action (can take up to two minutes). Returns what happened; throws with the reason. */
    @JvmStatic external fun runPcAction(handle: Long, hostId: String, actionId: String): String

    /** Whether the PC answers within timeoutMs. */
    @JvmStatic external fun reachable(handle: Long, hostId: String, timeoutMs: Int): Boolean

    /** The phone's network changed (wifi to mobile data and back): tell the
     * core so live and future connections find the best path again at once. */
    @JvmStatic external fun networkChanged(handle: Long)

    /** Sends wake packets on the network this phone is on. Returns packets sent (0: none). */
    @JvmStatic external fun wakeLocal(macs: String, broadcasts: String): Int

    @JvmStatic external fun connect(
        handle: Long, hostId: String, deviceName: String,
        maxWidth: Int, maxHeight: Int, kbps: Int, fps: Int, hevc: Boolean, cacheDir: String,
        /** Mute the PC's own speakers while its sound plays here. */
        mutePc: Boolean,
        /** Give up after this long. */
        withinMs: Int,
    ): Long

    /** A connection only for sending files (Share menu); use sendFile, nextEvent and disconnect on it. */
    @JvmStatic external fun connectFiles(handle: Long, hostId: String): Long

    /** Fetches files on a connection of its own: the PC keeps them waiting (see Event.FilesWaiting),
     *  so a file goes on even after the remote-control session ends. PCs from 0.21 on. */
    @JvmStatic external fun fetchFiles(handle: Long, hostId: String, cacheDir: String): Long

    /** Asks the PC to open its file picker and send what is chosen to this phone. Only for PCs that
     *  list FEATURE_PICK_FILES. */
    @JvmStatic external fun pickFiles(session: Long)

    /** Cancels a file transfer by its id (see Event.Transfer). Does nothing when it is already over. */
    @JvmStatic external fun cancelTransfer(session: Long, id: Int)

    /** Sends a file; the core takes over `fd`. Returns the transfer id (see Event.Transfer). */
    @JvmStatic external fun sendFile(session: Long, fd: Int, name: String, size: Long): Int
    @JvmStatic external fun clipboard(session: Long, text: String)

    /** Next event (see Event.parse) or null after timeoutMs. */
    @JvmStatic external fun nextEvent(session: Long, timeoutMs: Int): ByteArray?

    /** Next Opus packet of the PC's sound, or null after timeoutMs. Stop calling it before disconnect. */
    @JvmStatic external fun nextAudio(session: Long, timeoutMs: Int): ByteArray?

    @JvmStatic external fun pointerMove(session: Long, dx: Float, dy: Float)
    @JvmStatic external fun pointerTo(session: Long, x: Float, y: Float)
    @JvmStatic external fun button(session: Long, code: Int, pressed: Boolean)
    @JvmStatic external fun scroll(session: Long, dx: Float, dy: Float)
    @JvmStatic external fun key(session: Long, code: Int, pressed: Boolean)
    @JvmStatic external fun text(session: Long, text: String)
    @JvmStatic external fun setQuality(session: Long, kbps: Int, fps: Int)
    @JvmStatic external fun requestKeyframe(session: Long)
    @JvmStatic external fun disconnect(session: Long)

    /** A shortcut from the menu, by its number (see Event.Features). PCs from 0.6 on. */
    @JvmStatic external fun shortcut(session: Long, number: Int)

    /** Show another of the PC's screens (an index into Event.Screens). PCs from 0.6 on. */
    @JvmStatic external fun chooseScreen(session: Long, index: Int)

    /** Pass the phone's microphone to the PC (Opus packets sent via sendMic). PCs from 0.16 on. */
    @JvmStatic external fun micStart(session: Long, sampleRate: Int, channels: Int)
    @JvmStatic external fun micStop(session: Long)
    @JvmStatic external fun sendMic(session: Long, packet: ByteArray)

    const val FEATURE_MIC = 8
    /** The PC can open its file picker and send what is chosen here (ClientMsg::PickFiles). */
    const val FEATURE_PICK_FILES = 16

    /** The most clipboard text that fits in one message (UTF-8 bytes), same as the Rust core. */
    const val MAX_CLIPBOARD = 60 * 1024

    const val BTN_LEFT = 0x110
    const val BTN_RIGHT = 0x111
    const val BTN_MIDDLE = 0x112

    /** Shortcut numbers (the order of Shortcut::ALL in crates/proto) and what the menu calls them. */
    val SHORTCUTS = listOf(
        "Switch window", "Close window", "App menu", "Task manager", "Lock screen",
        "Screenshot", "Steam menu", "Quick menu", "Show desktop",
    )

    /** One shared client per app process. */
    @Volatile private var handle = 0L

    @Synchronized
    fun client(store: Store): Long {
        if (handle == 0L) handle = create(store.secretKey())
        return handle
    }

    /** One listener for the whole app process: every time the phone's default
     * network appears, goes or changes, tell the core so live and future
     * connections (sessions, files, the PC list) find the best path again at
     * once. Without this a wifi to mobile data switch breaks the connection,
     * because iroh cannot see the change by itself on Android. */
    private val netWatched = java.util.concurrent.atomic.AtomicBoolean(false)

    fun watchNetwork(context: Context) {
        if (!netWatched.compareAndSet(false, true)) return
        val cm = context.applicationContext.getSystemService(ConnectivityManager::class.java) ?: return
        cm.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) = networkGoneOrChanged()
            override fun onLost(network: Network) = networkGoneOrChanged()
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) = networkGoneOrChanged()
            override fun onLinkPropertiesChanged(network: Network, props: LinkProperties) = networkGoneOrChanged()
        })
    }

    private fun networkGoneOrChanged() {
        val h = handle
        if (h != 0L) runCatching { networkChanged(h) }
    }
}

sealed class Event {
    data class Frame(val keyframe: Boolean, val ptsUs: Long, val data: ByteArray, val offset: Int) : Event()
    data class VideoFormat(val hevc: Boolean, val width: Int, val height: Int, val fps: Int) : Event()
    data class Notice(val text: String) : Event()
    /** The session ended. `lost`: the connection itself broke, so the app may
     * try again by itself; false when the PC ended it on purpose. */
    data class Closed(val reason: String, val lost: Boolean) : Event()
    data class Latency(val rttMs: Int) : Event()
    data class Connected(val hostName: String) : Event()
    data class Clipboard(val text: String) : Event()
    /** A file on its way; `incoming` means PC → phone. */
    data class Transfer(val id: Int, val incoming: Boolean, val name: String, val done: Long, val total: Long) : Event()
    /** When ok: an incoming file's temporary path, or the name the PC saved an outgoing one under. Else the reason. */
    data class TransferDone(val id: Int, val incoming: Boolean, val name: String, val ok: Boolean, val detail: String) : Event()
    /** Where the PC's pointer tip is, 0–1 across the picture (only from PCs that leave it out of the video). */
    data class Cursor(val x: Float, val y: Float, val visible: Boolean) : Event()
    /**
     * What the PC's pointer looks like: `width`×`height` pixels as ARGB ints (for Bitmap.createBitmap),
     * tip at (hotX, hotY), drawn at width/screenWidth of the picture's width.
     */
    class CursorShape(
        val width: Int, val height: Int, val hotX: Int, val hotY: Int,
        val screenWidth: Int, val argb: IntArray,
    ) : Event()

    /** A text box on the PC got (true) or lost (false) keyboard focus. */
    data class TextFocus(val active: Boolean) : Event()

    /** Whether the PC's clipboard works right now (PCs that send it; false = copy and paste are off). */
    data class ClipboardState(val on: Boolean) : Event()

    /** This many files wait on the PC for the phone to fetch on its own connection (PCs from 0.21 on). */
    data class FilesWaiting(val count: Int) : Event()

    /** The PC's sound starts (or starts again); packets come from Core.nextAudio. */
    data class AudioStart(val sampleRate: Int, val channels: Int) : Event()

    /** The PC's network cards that can wake it, comma-separated, to keep for waking it later. */
    data class WakeInfo(val macs: String) : Event()

    /** What the PC can do (PCs from 0.6 on): feature bits and the shortcuts it knows (by number). */
    data class Features(val bits: Int, val shortcuts: List<Int>) : Event()

    /** The PC's screens (name, width, height) and which one is showing (PCs from 0.6 on, with 2+ screens). */
    data class Screens(val current: Int, val screens: List<ScreenInfo>) : Event()

    data class ScreenInfo(val name: String, val width: Int, val height: Int)

    companion object {
        private fun u32(b: ByteArray, i: Int) =
            (b[i].toInt() and 0xff) or ((b[i + 1].toInt() and 0xff) shl 8) or
                ((b[i + 2].toInt() and 0xff) shl 16) or ((b[i + 3].toInt() and 0xff) shl 24)

        private fun u16(b: ByteArray, i: Int) = (b[i].toInt() and 0xff) or ((b[i + 1].toInt() and 0xff) shl 8)

        private fun f32(b: ByteArray, i: Int) = java.lang.Float.intBitsToFloat(u32(b, i))

        /** RGBA bytes (not premultiplied) to ARGB ints. */
        private fun argb(b: ByteArray, from: Int, n: Int) = IntArray(n) { k ->
            val i = from + k * 4
            ((b[i + 3].toInt() and 0xff) shl 24) or ((b[i].toInt() and 0xff) shl 16) or
                ((b[i + 1].toInt() and 0xff) shl 8) or (b[i + 2].toInt() and 0xff)
        }

        private fun u64(b: ByteArray, i: Int): Long {
            var v = 0L
            for (k in 7 downTo 0) v = (v shl 8) or (b[i + k].toLong() and 0xff)
            return v
        }

        fun parse(b: ByteArray): Event? = when (b[0].toInt()) {
            1 -> Frame(b[1].toInt() != 0, u64(b, 2), b, 10)
            2 -> VideoFormat(b[1].toInt() == 1, u32(b, 2), u32(b, 6), u32(b, 10))
            3 -> Notice(String(b, 1, b.size - 1))
            4 -> Closed(String(b, 2, b.size - 2), b[1].toInt() != 0)
            5 -> Latency(u32(b, 1))
            6 -> Connected(String(b, 1, b.size - 1))
            7 -> Clipboard(String(b, 1, b.size - 1))
            8 -> Transfer(u32(b, 1), b[5].toInt() != 0, String(b, 22, b.size - 22), u64(b, 6), u64(b, 14))
            9 -> {
                val n = u32(b, 7)
                TransferDone(u32(b, 1), b[5].toInt() != 0, String(b, 11, n), b[6].toInt() != 0, String(b, 11 + n, b.size - 11 - n))
            }
            10 -> Cursor(f32(b, 1), f32(b, 5), b[9].toInt() != 0)
            11 -> {
                val w = u16(b, 1); val h = u16(b, 3)
                if (w == 0 || h == 0 || b.size < 17 + w * h * 4) null
                else CursorShape(w, h, u16(b, 5), u16(b, 7), u32(b, 9), argb(b, 17, w * h))
            }
            12 -> AudioStart(u32(b, 1), b[5].toInt() and 0xff)
            13 -> WakeInfo(String(b, 1, b.size - 1))
            14 -> if (b.size < 6) null else Features(u32(b, 1), (6 until b.size).map { b[it].toInt() and 0xff })
            15 -> if (b.size < 5) null else Screens(
                u32(b, 1),
                String(b, 5, b.size - 5).split('\n').mapNotNull { line ->
                    val f = line.split('\t')
                    if (f.size < 3) null else ScreenInfo(f[0], f[1].toIntOrNull() ?: 0, f[2].toIntOrNull() ?: 0)
                },
            )
            16 -> if (b.size < 2) null else TextFocus(b[1].toInt() != 0)
            17 -> if (b.size < 2) null else ClipboardState(b[1].toInt() != 0)
            18 -> if (b.size < 5) null else FilesWaiting(u32(b, 1))
            else -> null
        }
    }
}
