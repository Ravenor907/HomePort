package app.homeport.update

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import android.util.Log
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/** A newer version: its number, what's new (plain words), and where its APK is with its checksum. */
data class Release(val version: String, val notes: String, val url: String, val sha256: String)

/**
 * Updates from Homeport's public update channel: a small JSON file listing the newest
 * version of each part. Shared by the phone app and the Wake Helper.
 *
 * Safety: the APK's SHA-256 must match the list before it is installed, and Android only
 * installs it over this app when it is signed with the same key.
 */
object Updates {
    private const val TAG = "HomeportUpdates"
    private const val MAX_MANIFEST = 64 * 1024
    private const val MAX_APK = 300L * 1024 * 1024

    /** True when version [a] is newer than [b], comparing the numbers between dots ("0.10" > "0.9"). */
    fun isNewer(a: String, b: String): Boolean {
        val pa = parts(a)
        val pb = parts(b)
        for (i in 0 until maxOf(pa.size, pb.size)) {
            val x = pa.getOrElse(i) { 0 }
            val y = pb.getOrElse(i) { 0 }
            if (x != y) return x > y
        }
        return false
    }

    private fun parts(v: String) =
        v.trim().removePrefix("v").split('.').map { p -> p.takeWhile { it.isDigit() }.toIntOrNull() ?: 0 }

    private fun open(url: String): HttpURLConnection {
        val c = URL(url).openConnection() as HttpURLConnection
        c.connectTimeout = 15_000
        c.readTimeout = 30_000
        c.instanceFollowRedirects = true
        c.setRequestProperty("User-Agent", "Homeport")
        if (c.responseCode !in 200..299) {
            val code = c.responseCode
            c.disconnect()
            throw IOException(if (code == 404) "no update information was found" else "the update server answered $code")
        }
        return c
    }

    /** The newest release of [part] ("phone" or "wake_helper"). Throws with a plain-words reason. */
    fun latest(manifestUrl: String, part: String): Release {
        val c = try {
            open(manifestUrl)
        } catch (e: IOException) {
            throw IOException("couldn't reach the update server (${e.message ?: "no connection"})", e)
        }
        val text = try {
            c.inputStream.use { input ->
                val buf = java.io.ByteArrayOutputStream()
                val chunk = ByteArray(8192)
                while (true) {
                    val n = input.read(chunk)
                    if (n < 0) break
                    buf.write(chunk, 0, n)
                    if (buf.size() > MAX_MANIFEST) throw IOException("the update information is too large")
                }
                buf.toString("UTF-8")
            }
        } finally {
            c.disconnect()
        }
        try {
            val j = JSONObject(text)
            val p = j.getJSONObject(part)
            val sha = p.getString("sha256").trim().lowercase()
            require(sha.length == 64 && sha.all { it in "0123456789abcdef" })
            return Release(j.getString("version").trim(), j.optString("notes", "").trim(), p.getString("url").trim(), sha)
        } catch (e: Exception) {
            throw IOException("the update information couldn't be read", e)
        }
    }

    /** Where a release's APK is kept once downloaded and checked. */
    fun apkFile(dir: File, r: Release) = File(dir, "Homeport-update-${r.version}.apk")

    /** True when [file] is there and matches the release's checksum. */
    fun isReady(file: File, r: Release) = file.isFile && sha256(file) == r.sha256

    /**
     * Downloads the APK into [dir] (removing older downloads) and checks its SHA-256.
     * [progress] gets (bytes done, total or -1). Returns the checked file; throws otherwise.
     */
    fun download(r: Release, dir: File, progress: (Long, Long) -> Unit = { _, _ -> }): File {
        dir.mkdirs()
        val dest = apkFile(dir, r)
        if (isReady(dest, r)) return dest
        dir.listFiles()?.forEach { if (it.name.startsWith("Homeport-update")) it.delete() }
        val part = File(dir, "Homeport-update.part")
        val c = open(r.url)
        try {
            val total = c.contentLengthLong
            if (total > MAX_APK) throw IOException("the update is unexpectedly large")
            val md = MessageDigest.getInstance("SHA-256")
            var done = 0L
            c.inputStream.use { input ->
                part.outputStream().use { out ->
                    val buf = ByteArray(64 * 1024)
                    var last = 0L
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        out.write(buf, 0, n)
                        md.update(buf, 0, n)
                        done += n
                        if (done > MAX_APK) throw IOException("the update is unexpectedly large")
                        if (done - last > 256 * 1024) {
                            last = done
                            progress(done, total)
                        }
                    }
                    out.fd.sync()
                }
            }
            progress(done, total)
            val got = md.digest().joinToString("") { "%02x".format(it) }
            if (got != r.sha256) {
                part.delete()
                throw IOException("the downloaded update was damaged (its checksum doesn't match); try again")
            }
            if (!part.renameTo(dest)) throw IOException("couldn't keep the downloaded update")
            return dest
        } finally {
            c.disconnect()
            if (part.exists() && !dest.exists()) part.delete()
        }
    }

    private fun sha256(f: File): String {
        val md = MessageDigest.getInstance("SHA-256")
        f.inputStream().use { input ->
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    /**
     * Asks Android to install [apk] over this app, without a confirmation where Android allows
     * it (Android 12 and later, for an app updating itself). The result arrives at
     * [InstallReceiver]; with [confirm] it shows Android's confirmation when one is needed
     * (someone is using the app), otherwise it only reports that one is needed.
     */
    fun install(ctx: Context, apk: File, confirm: Boolean) {
        val pi = ctx.packageManager.packageInstaller
        // Leftovers from an earlier try would only take space (their "aborted" results are ignored).
        InstallReceiver.currentSession = -1
        pi.mySessions.forEach { runCatching { pi.abandonSession(it.sessionId) } }
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(ctx.packageName)
        params.setSize(apk.length())
        if (Build.VERSION.SDK_INT >= 31) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        if (Build.VERSION.SDK_INT >= 33) params.setPackageSource(PackageInstaller.PACKAGE_SOURCE_DOWNLOADED_FILE)
        val id = pi.createSession(params)
        pi.openSession(id).use { s ->
            s.openWrite("homeport.apk", 0, apk.length()).use { out ->
                apk.inputStream().use { it.copyTo(out, 64 * 1024) }
                s.fsync(out)
            }
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
            val status = PendingIntent.getBroadcast(
                ctx, id,
                Intent(ctx, InstallReceiver::class.java).setPackage(ctx.packageName).putExtra(InstallReceiver.EXTRA_CONFIRM, confirm),
                flags,
            )
            Log.i(TAG, "installing ${apk.name} (session $id, confirm=$confirm)")
            InstallReceiver.currentSession = id
            s.commit(status.intentSender)
        }
    }
}

/**
 * Hears how an install went. A needed confirmation is shown at once when someone is using the
 * app (it was asked to), and is otherwise kept for the app to show when it is opened.
 */
class InstallReceiver : BroadcastReceiver() {
    companion object {
        const val EXTRA_CONFIRM = "app.homeport.update.CONFIRM"

        /** Called with each result: (PackageInstaller status, Android's message). */
        @Volatile var listener: ((Int, String?) -> Unit)? = null

        /** A confirmation Android asked for that couldn't be shown yet (the app was in the background). */
        @Volatile var waitingConfirm: Intent? = null

        /** Whether one of the app's screens is in front (set by the app). */
        @Volatile var inFront = false

        /** The install being waited for; results of other (abandoned) sessions are ignored. */
        @Volatile var currentSession = -1
    }

    override fun onReceive(ctx: Context, intent: Intent) {
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        val msg = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
        val session = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
        Log.i("HomeportUpdates", "install status $status (session $session): $msg")
        if (session != currentSession) return
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            @Suppress("DEPRECATION")
            val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT)
            if (confirm != null && intent.getBooleanExtra(EXTRA_CONFIRM, false)) {
                confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                if (inFront) {
                    try {
                        ctx.startActivity(confirm)
                    } catch (e: Exception) {
                        waitingConfirm = confirm
                    }
                } else {
                    waitingConfirm = confirm
                }
            }
        }
        listener?.invoke(status, msg)
    }
}
