package app.homeport

import android.content.Context
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject

data class Pc(val id: String, val name: String, val lastUsed: Long = 0)

/**
 * App-private storage: the phone's key and the PCs it is paired with.
 * Excluded from cloud backup and device transfer (see res/xml/no_backup.xml).
 */
class Store(context: Context) {
    private val prefs = context.getSharedPreferences("homeport", Context.MODE_PRIVATE)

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
            arr.getJSONObject(it).let { o -> Pc(o.getString("id"), o.getString("name"), o.optLong("lastUsed", 0)) }
        }
    }

    private fun write(list: List<Pc>) {
        val arr = JSONArray()
        list.forEach { arr.put(JSONObject().put("id", it.id).put("name", it.name).put("lastUsed", it.lastUsed)) }
        prefs.edit().putString("pcs", arr.toString()).apply()
    }

    /** Adds or replaces a PC, keeping the list order. */
    fun savePc(pc: Pc) {
        val list = pcs()
        write(if (list.any { it.id == pc.id }) list.map { if (it.id == pc.id) pc else it } else list + pc)
    }

    fun renamePc(id: String, name: String) {
        write(pcs().map { if (it.id == id) it.copy(name = name) else it })
    }

    fun markUsed(id: String) {
        write(pcs().map { if (it.id == id) it.copy(lastUsed = System.currentTimeMillis()) else it })
    }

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
        get() = prefs.getFloat("pointerSpeed", 1f)
        set(v) = prefs.edit().putFloat("pointerSpeed", v).apply()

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

    var showLatency: Boolean
        get() = prefs.getBoolean("showLatency", true)
        set(v) = prefs.edit().putBoolean("showLatency", v).apply()
}
