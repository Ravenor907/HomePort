package app.homeport

import android.content.Context
import android.os.Build
import java.io.File
import java.io.FileOutputStream
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.Executors

/**
 * The developer log: detailed notes that help find problems. Lines go to
 * `app.log` (the Rust core writes `core.log` next to it), each capped at
 * 2 MiB with one older `.1` file. Written on one background thread, never
 * synced. Never put personal text (typed text, clipboard, file names) here.
 */
object DevLog {
    private const val MAX_BYTES = 2L shl 20
    private val io = Executors.newSingleThreadExecutor { r -> Thread(r, "homeport-devlog").apply { isDaemon = true } }
    private var dir: File? = null
    private var out: FileOutputStream? = null
    private var size = 0L
    private var started = false

    /** Safe to call from every activity: only the first call does anything. */
    @Synchronized
    fun init(context: Context) {
        if (started) return
        started = true
        val d = context.getExternalFilesDir("devlog") ?: File(context.filesDir, "devlog")
        d.mkdirs()
        dir = d
        runCatching { Core.initLog(d.absolutePath) }
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { t, e ->
            writeNow("E", "crash", "uncaught in ${t.name}\n" + android.util.Log.getStackTraceString(e))
            previous?.uncaughtException(t, e)
        }
        val dm = context.resources.displayMetrics
        val info = runCatching { context.packageManager.getPackageInfo(context.packageName, 0) }.getOrNull()
        @Suppress("DEPRECATION")
        val code = info?.let { if (Build.VERSION.SDK_INT >= 28) it.longVersionCode else it.versionCode.toLong() }
        i("app", "start version=${info?.versionName} code=$code android=${Build.VERSION.RELEASE} sdk=${Build.VERSION.SDK_INT} " +
            "device=${Build.MANUFACTURER} ${Build.MODEL} screen=${dm.widthPixels}x${dm.heightPixels} density=${dm.density}")
    }

    fun i(tag: String, msg: String) = add("I", tag, msg)
    fun w(tag: String, msg: String) = add("W", tag, msg)
    fun e(tag: String, msg: String, t: Throwable? = null) =
        add("E", tag, if (t == null) msg else msg + "\n" + android.util.Log.getStackTraceString(t))

    /** The files the Share button sends, oldest first (those that exist). */
    fun files(): List<File> {
        val d = dir ?: return emptyList()
        return listOf("app.log.1", "app.log", "core.log.1", "core.log").map { File(d, it) }.filter { it.isFile && it.length() > 0 }
    }

    private fun line(level: String, tag: String, msg: String): String {
        val ts = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss.SSS", Locale.US).format(Date())
        return "$ts $level $tag: $msg\n"
    }

    private fun add(level: String, tag: String, msg: String) {
        val text = line(level, tag, msg)
        runCatching { io.execute { write(text) } }
    }

    /** For a crash: the process is about to die, so write on this thread. */
    private fun writeNow(level: String, tag: String, msg: String) {
        val text = line(level, tag, msg)
        runCatching { io.submit { write(text) }.get(2, java.util.concurrent.TimeUnit.SECONDS) }
    }

    private fun write(text: String) {
        val d = dir ?: return
        try {
            if (out == null) {
                val f = File(d, "app.log")
                size = f.length()
                out = FileOutputStream(f, true)
            }
            if (size >= MAX_BYTES) {
                out?.close(); out = null
                val f = File(d, "app.log")
                f.renameTo(File(d, "app.log.1"))
                out = FileOutputStream(f, true)
                size = 0
            }
            val b = text.toByteArray()
            out?.write(b)
            size += b.size
        } catch (_: Exception) {
        }
    }
}
