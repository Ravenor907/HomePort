package app.homeport

import android.content.Context
import android.content.SharedPreferences
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject

/** A paired PC. `macs`: its network cards that can wake it (comma-separated), learned while connected. `addrs`: its last-known network addresses, learned while connected, so reconnects go straight there. */
data class Pc(val id: String, val name: String, val lastUsed: Long = 0, val macs: String = "", val lastOnline: Long = 0, val addrs: String = "")

/** A paired wake helper (a TV or other always-on device at home that wakes PCs). */
data class Helper(val id: String, val name: String)

/**
 * App-private storage: the phone's key and the PCs it is paired with.
 * Excluded from cloud backup and device transfer (see res/xml/no_backup.xml).
 */
class Store(context: Context) {
    /** App-private prefs. Public so a live session can watch for setting changes made elsewhere. */
    val prefs: SharedPreferences = context.getSharedPreferences("homeport", Context.MODE_PRIVATE)

    @Synchronized
    fun secretKey(): ByteArray {
        prefs.getString("key", null)?.let { return Base64.decode(it, Base64.NO_WRAP) }
        val k = Core.generateKey()
        prefs.edit().putString("key", Base64.encodeToString(k, Base64.NO_WRAP)).apply()
        return k
    }

    fun pcs(): List<Pc> {
        val arr = JSONArray(prefs.getString("pcs", "[]"))
        return (0 until arr.length()).map {
            arr.getJSONObject(it).let { o ->
                Pc(o.getString("id"), o.getString("name"), o.optLong("lastUsed", 0), o.optString("macs", ""), o.optLong("lastOnline", 0), o.optString("addrs", ""))
            }
        }
    }

    @Synchronized
    private fun write(list: List<Pc>) {
        val arr = JSONArray()
        list.forEach {
            arr.put(JSONObject().put("id", it.id).put("name", it.name).put("lastUsed", it.lastUsed).put("macs", it.macs).put("lastOnline", it.lastOnline).put("addrs", it.addrs))
        }
        prefs.edit().putString("pcs", arr.toString()).apply()
    }

    /** Adds a PC, or renames it when paired again (keeping what was learned about it), keeping the list order. */
    @Synchronized
    fun savePc(pc: Pc) {
        val list = pcs()
        write(
            if (list.any { it.id == pc.id }) list.map { if (it.id == pc.id) it.copy(name = pc.name) else it }
            else list + pc,
        )
    }

    /** Remembers the PC's network cards (sent by the PC in each session). */
    @Synchronized
    fun setMacs(id: String, macs: String) {
        if (macs.isNotBlank() && pcs().any { it.id == id && it.macs != macs }) write(pcs().map { if (it.id == id) it.copy(macs = macs) else it })
    }

    /** Remembers the PC's last-known network addresses, so reconnects dial it straight away. */
    @Synchronized
    fun setAddrs(id: String, addrs: String) {
        if (addrs.isNotBlank() && pcs().any { it.id == id && it.addrs != addrs }) write(pcs().map { if (it.id == id) it.copy(addrs = addrs) else it })
    }

    fun helpers(): List<Helper> {
        val arr = JSONArray(prefs.getString("helpers", "[]"))
        return (0 until arr.length()).map { arr.getJSONObject(it).let { o -> Helper(o.getString("id"), o.getString("name")) } }
    }

    @Synchronized
    private fun writeHelpers(list: List<Helper>) {
        val arr = JSONArray()
        list.forEach { arr.put(JSONObject().put("id", it.id).put("name", it.name)) }
        prefs.edit().putString("helpers", arr.toString()).apply()
    }

    @Synchronized
    fun saveHelper(h: Helper) {
        val list = helpers()
        writeHelpers(if (list.any { it.id == h.id }) list.map { if (it.id == h.id) h else it } else list + h)
    }

    @Synchronized
    fun removeHelper(id: String) = writeHelpers(helpers().filter { it.id != id })

    @Synchronized
    fun renamePc(id: String, name: String) {
        write(pcs().map { if (it.id == id) it.copy(name = name) else it })
    }

    @Synchronized
    fun markUsed(id: String) {
        val now = System.currentTimeMillis()
        write(pcs().map { if (it.id == id) it.copy(lastUsed = now, lastOnline = now) else it })
    }

    /** The PC answered at [at] (epoch ms). */
    @Synchronized
    fun setOnline(id: String, at: Long = System.currentTimeMillis()) {
        write(pcs().map { if (it.id == id) it.copy(lastOnline = at) else it })
    }

    @Synchronized
    fun removePc(id: String) = write(pcs().filter { it.id != id })

    var kbps: Int
        get() = prefs.getInt("kbps", 12000)
        set(v) = prefs.edit().putInt("kbps", v).apply()

    var fps: Int
        get() = prefs.getInt("fps", 60)
        set(v) = prefs.edit().putInt("fps", v).apply()

    var touchMode: Boolean
        get() = prefs.getBoolean("touchMode", false)
        set(v) = prefs.edit().putBoolean("touchMode", v).apply()

    /** Pointer speed multiplier for trackpad mode. */
    var pointerSpeed: Float
        get() = prefs.getFloat("pointerSpeed", 0.875f)
        set(v) = prefs.edit().putFloat("pointerSpeed", v).apply()

    /** Scroll speed multiplier for two-finger scrolling. */
    var scrollSpeed: Float
        get() = prefs.getFloat("scrollSpeed", 0.4f)
        set(v) = prefs.edit().putFloat("scrollSpeed", v).apply()

    /** Vertical scroll direction. On (the standard) moves the page like a mouse wheel. */
    var scrollInverted: Boolean
        get() = prefs.getBoolean("scrollInverted", true)
        set(v) = prefs.edit().putBoolean("scrollInverted", v).apply()

    /** Fixed cursor: the cursor stays in the middle of the screen and the picture moves under it.
     *  Off (dynamic): the cursor moves freely over the picture and the screen follows it. */
    var fixedCursor: Boolean
        get() = prefs.getBoolean("fixedCursor", false)
        set(v) = prefs.edit().putBoolean("fixedCursor", v).apply()

    /** Ask for the phone's fingerprint/face/screen lock before waking a PC. */
    var confirmWake: Boolean
        get() = prefs.getBoolean("confirmWake", true)
        set(v) = prefs.edit().putBoolean("confirmWake", v).apply()

    var appLock: Boolean
        get() = prefs.getBoolean("appLock", false)
        set(v) = prefs.edit().putBoolean("appLock", v).apply()

    var gestureHelpSeen: Boolean
        get() = prefs.getBoolean("gestureHelpSeen", false)
        set(v) = prefs.edit().putBoolean("gestureHelpSeen", v).apply()

    /** Time of the phone clipboard entry last shared with a PC (either way), so it isn't sent twice. */
    var clipSyncedAt: Long
        get() = prefs.getLong("clipSyncedAt", 0)
        set(v) = prefs.edit().putLong("clipSyncedAt", v).apply()

    /** Mute the PC's speakers while connected (its sound plays on the phone). */
    var mutePc: Boolean
        get() = prefs.getBoolean("mutePc", true)
        set(v) = prefs.edit().putBoolean("mutePc", v).apply()

    /** Look for a newer Homeport now and then when the app opens. */
    var autoUpdate: Boolean
        get() = prefs.getBoolean("autoUpdate", true)
        set(v) = prefs.edit().putBoolean("autoUpdate", v).apply()

    /** When the app last looked for an update (ms). */
    var lastUpdateCheck: Long
        get() = prefs.getLong("lastUpdateCheck", 0)
        set(v) = prefs.edit().putLong("lastUpdateCheck", v).apply()

    var showLatency: Boolean
        get() = prefs.getBoolean("showLatency", true)
        set(v) = prefs.edit().putBoolean("showLatency", v).apply()

    /** Vertical position of the edge handle as a fraction of screen height (0 = top, 1 = bottom). */
    /** Open the phone keyboard by itself when a text box on the PC has focus. */
    var autoKeyboard: Boolean
        get() = prefs.getBoolean("autoKeyboard", true)
        set(v) = prefs.edit().putBoolean("autoKeyboard", v).apply()

    /** Turn the phone's microphone on automatically when connecting to a PC that supports it. */
    var autoMic: Boolean
        get() = prefs.getBoolean("autoMic", true)
        set(v) = prefs.edit().putBoolean("autoMic", v).apply()

    var handleYFraction: Float
        get() = prefs.getFloat("handleYFraction", 0.5f)
        set(v) = prefs.edit().putFloat("handleYFraction", v).apply()
}
