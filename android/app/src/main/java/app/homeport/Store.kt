package app.homeport

import android.content.Context
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject

data class Pc(val id: String, val name: String)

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
        return (0 until arr.length()).map { arr.getJSONObject(it).let { o -> Pc(o.getString("id"), o.getString("name")) } }
    }

    fun savePc(pc: Pc) {
        val list = pcs().filter { it.id != pc.id } + pc
        val arr = JSONArray()
        list.forEach { arr.put(JSONObject().put("id", it.id).put("name", it.name)) }
        prefs.edit().putString("pcs", arr.toString()).apply()
    }

    fun removePc(id: String) {
        val arr = JSONArray()
        pcs().filter { it.id != id }.forEach { arr.put(JSONObject().put("id", it.id).put("name", it.name)) }
        prefs.edit().putString("pcs", arr.toString()).apply()
    }

    var kbps: Int
        get() = prefs.getInt("kbps", 12000)
        set(v) = prefs.edit().putInt("kbps", v).apply()

    var fps: Int
        get() = prefs.getInt("fps", 60)
        set(v) = prefs.edit().putInt("fps", v).apply()

    var touchMode: Boolean
        get() = prefs.getBoolean("touchMode", false)
        set(v) = prefs.edit().putBoolean("touchMode", v).apply()
}
