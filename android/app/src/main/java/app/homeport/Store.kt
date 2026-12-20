package app.homeport

import android.content.Context
import android.content.SharedPreferences
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty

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

    /** Replaces the stored PC [id] with [edit]'s result, keeping the list order. */
    @Synchronized
    private fun updatePc(id: String, edit: (Pc) -> Pc) {
        write(pcs().map { if (it.id == id) edit(it) else it })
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
        if (macs.isNotBlank() && pcs().any { it.id == id && it.macs != macs }) updatePc(id) { it.copy(macs = macs) }
    }

    /** Remembers the PC's last-known network addresses, so reconnects dial it straight away. */
    @Synchronized
    fun setAddrs(id: String, addrs: String) {
        if (addrs.isNotBlank() && pcs().any { it.id == id && it.addrs != addrs }) updatePc(id) { it.copy(addrs = addrs) }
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
    fun renamePc(id: String, name: String) = updatePc(id) { it.copy(name = name) }

    @Synchronized
    fun markUsed(id: String) {
        val now = System.currentTimeMillis()
        updatePc(id) { it.copy(lastUsed = now, lastOnline = now) }
    }

    /** The PC answered at [at] (epoch ms). */
    @Synchronized
    fun setOnline(id: String, at: Long = System.currentTimeMillis()) = updatePc(id) { it.copy(lastOnline = at) }

    @Synchronized
    fun removePc(id: String) = write(pcs().filter { it.id != id })

    var kbps: Int by intPref("kbps", 12000)
    var fps: Int by intPref("fps", 60)
    var touchMode: Boolean by boolPref("touchMode", false)

    /** Pointer speed multiplier for trackpad mode. */
    var pointerSpeed: Float by floatPref("pointerSpeed", 0.875f)

    /** Scroll speed multiplier for two-finger scrolling. */
    var scrollSpeed: Float by floatPref("scrollSpeed", 0.4f)

    /** Vertical scroll direction. On (the standard) moves the page like a mouse wheel. */
    var scrollInverted: Boolean by boolPref("scrollInverted", true)

    /** Fixed cursor: the cursor stays in the middle of the screen and the picture moves under it.
     *  Off (dynamic): the cursor moves freely over the picture and the screen follows it. */
    var fixedCursor: Boolean by boolPref("fixedCursor", false)

    /** Ask for the phone's fingerprint/face/screen lock before waking a PC. */
    var confirmWake: Boolean by boolPref("confirmWake", true)

    var appLock: Boolean by boolPref("appLock", false)
    var gestureHelpSeen: Boolean by boolPref("gestureHelpSeen", false)

    /** Time of the phone clipboard entry last shared with a PC (either way), so it isn't sent twice. */
    var clipSyncedAt: Long by longPref("clipSyncedAt", 0)

    /** Mute the PC's speakers while connected (its sound plays on the phone). */
    var mutePc: Boolean by boolPref("mutePc", true)

    /** Look for a newer Homeport now and then when the app opens. */
    var autoUpdate: Boolean by boolPref("autoUpdate", true)

    /** When the app last looked for an update (ms). */
    var lastUpdateCheck: Long by longPref("lastUpdateCheck", 0)

    var showLatency: Boolean by boolPref("showLatency", true)

    /** Open the phone keyboard by itself when a text box on the PC has focus. */
    var autoKeyboard: Boolean by boolPref("autoKeyboard", true)

    /** Turn the phone's microphone on automatically when connecting to a PC that supports it. */
    var autoMic: Boolean by boolPref("autoMic", true)

    /** Vertical position of the edge handle as a fraction of screen height (0 = top, 1 = bottom). */
    var handleYFraction: Float by floatPref("handleYFraction", 0.5f)
}

// ------------------------------------------------- SharedPreferences delegates --

/** Property delegates for the settings below: one get/set plumbing instead of 18 hand-written pairs. */
private fun intPref(key: String, default: Int) = object : ReadWriteProperty<Store, Int> {
    override fun getValue(thisRef: Store, property: KProperty<*>) = thisRef.prefs.getInt(key, default)
    override fun setValue(thisRef: Store, property: KProperty<*>, value: Int) = thisRef.prefs.edit().putInt(key, value).apply()
}

private fun boolPref(key: String, default: Boolean) = object : ReadWriteProperty<Store, Boolean> {
    override fun getValue(thisRef: Store, property: KProperty<*>) = thisRef.prefs.getBoolean(key, default)
    override fun setValue(thisRef: Store, property: KProperty<*>, value: Boolean) = thisRef.prefs.edit().putBoolean(key, value).apply()
}

private fun longPref(key: String, default: Long) = object : ReadWriteProperty<Store, Long> {
    override fun getValue(thisRef: Store, property: KProperty<*>) = thisRef.prefs.getLong(key, default)
    override fun setValue(thisRef: Store, property: KProperty<*>, value: Long) = thisRef.prefs.edit().putLong(key, value).apply()
}

private fun floatPref(key: String, default: Float) = object : ReadWriteProperty<Store, Float> {
    override fun getValue(thisRef: Store, property: KProperty<*>) = thisRef.prefs.getFloat(key, default)
    override fun setValue(thisRef: Store, property: KProperty<*>, value: Float) = thisRef.prefs.edit().putFloat(key, value).apply()
}

private fun stringPref(key: String, default: String) = object : ReadWriteProperty<Store, String> {
    override fun getValue(thisRef: Store, property: KProperty<*>) = thisRef.prefs.getString(key, default) ?: default
    override fun setValue(thisRef: Store, property: KProperty<*>, value: String) = thisRef.prefs.edit().putString(key, value).apply()
}
