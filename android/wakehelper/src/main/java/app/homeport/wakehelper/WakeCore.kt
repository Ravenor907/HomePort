package app.homeport.wakehelper

/** Bridge to the Rust wake helper (see crates/phone-core/src/jni_helper.rs). */
object WakeCore {
    init {
        System.loadLibrary("homeport_phone_core")
    }

    /** Starts listening for phones; keeps its files in `dir`. Returns a handle; throws with the reason. */
    @JvmStatic external fun start(dir: String, name: String, version: String): Long
    @JvmStatic external fun stop(handle: Long)

    /** A new one-time pairing offer, valid for 10 minutes: "QR text\nshort code" (the short code is typed on a PC or handheld). */
    @JvmStatic external fun pairingCode(handle: Long): String
    @JvmStatic external fun cancelPairing(handle: Long)

    /** What the screen shows, one item per line (see Helper::snapshot in the Rust code). */
    @JvmStatic external fun snapshot(handle: Long): String

    /** Goes up whenever something on screen changes. */
    @JvmStatic external fun changes(handle: Long): Long

    /** Adds a line to the helper's log. */
    @JvmStatic external fun note(handle: Long, text: String)

    /** The home network's broadcast addresses, comma-separated. */
    @JvmStatic external fun setBroadcasts(handle: Long, list: String)
    @JvmStatic external fun networkChanged(handle: Long)
    @JvmStatic external fun removePhone(handle: Long, id: String)
    @JvmStatic external fun removePc(handle: Long, name: String)

    /** Wakes a PC the helper knows. Returns packets sent; throws with the reason. */
    @JvmStatic external fun wakeNow(handle: Long, pcName: String): Int
}
