package app.homeport.wakehelper

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.provider.Settings
import android.util.Log
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import app.homeport.update.InstallReceiver
import app.homeport.update.Updates
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.thread
import kotlin.concurrent.write

/**
 * Keeps the wake helper running, also while the TV is in standby: a foreground
 * service holding a wake lock (so the processor keeps running) and a Wi-Fi lock
 * (so Wi-Fi doesn't doze). It tells the helper about network changes and logs
 * screen on/off, so its log shows what the TV did in standby.
 */
class HelperService : Service() {
    companion object {
        private const val TAG = "HomeportWakeHelper"
        private const val CHANNEL = "helper"

        /** Guards [handle]: calls hold it for reading, stopping takes it for writing, so the helper is never freed mid-call. */
        private val rw = ReentrantReadWriteLock()

        /** The running helper (0 until started). Only used through [use]. */
        @Volatile private var handle = 0L

        /** Why the helper couldn't start (it keeps trying), if it couldn't. */
        @Volatile var startError: String? = null
            private set

        /** Runs `block` with the running helper, or returns null when none runs. */
        fun <T> use(block: (Long) -> T): T? = rw.read {
            val h = handle
            if (h != 0L) block(h) else null
        }

        fun start(ctx: Context, why: String) {
            try {
                ContextCompat.startForegroundService(ctx, Intent(ctx, HelperService::class.java).putExtra("why", why))
            } catch (e: Exception) {
                Log.w(TAG, "couldn't start the helper service ($why)", e)
            }
        }

        /** Updates: look ~2 min after starting, then every 6 hours. */
        private const val FIRST_CHECK_MS = 2 * 60_000L
        private const val CHECK_EVERY_MS = 6 * 60 * 60_000L
        /** After a check that couldn't reach the update server (e.g. the network wasn't up yet). */
        private const val RETRY_MS = 30 * 60_000L

        /** Remembers updates between runs (shared with the helper's screen). */
        fun updatePrefs(ctx: Context) = ctx.getSharedPreferences("updates", Context.MODE_PRIVATE)

        /** Where downloaded updates are kept. */
        fun updateDir(ctx: Context) = java.io.File(ctx.filesDir, "updates")

        fun tvName(ctx: Context): String =
            Settings.Global.getString(ctx.contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() }
                ?: Build.MODEL ?: "TV"
    }

    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var netCallback: ConnectivityManager.NetworkCallback? = null
    private var screenReceiver: BroadcastReceiver? = null
    private var updater: Thread? = null
    /** The update being installed in the background, if any. */
    @Volatile private var installing: String? = null
    private val onInstall: (Int, String?) -> Unit = { status, msg -> installResult(status, msg) }
    /** Log lines from before the helper runs (kept short). */
    private val pending = ArrayDeque<String>()
    @Volatile private var destroyed = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        try {
            goForeground()
        } catch (e: Exception) {
            // Android may refuse (e.g. a restart it made itself from the background); try again later.
            Log.w(TAG, "couldn't run in the foreground", e)
            stopSelf()
            return
        }
        holdLocks()
        // Callbacks only reach the helper through use(), so they are safe before it runs and after it stops.
        watchNetwork()
        watchScreen()
        noteIfUpdated()
        InstallReceiver.listener = onInstall
        thread(name = "homeport-helper-start") { startHelper() }
        updater = thread(name = "homeport-helper-updates", isDaemon = true) { updateLoop() }
    }

    // ------------------------------------------------------------ updates --

    /** Set when this start follows an update (already noted). */
    private var updatedNoted = false

    /** After an update, says so once in the log, and clears what's no longer waiting. */
    private fun noteIfUpdated() {
        val prefs = updatePrefs(this)
        val now = BuildConfig.VERSION_NAME
        val before = prefs.getString("lastVersion", null)
        if (before != null && Updates.isNewer(now, before)) {
            note("Updated to $now.")
            updatedNoted = true
        }
        prefs.edit().putString("lastVersion", now).apply()
        val waiting = prefs.getString("waitingVersion", null)
        if (waiting == null || !Updates.isNewer(waiting, now)) {
            // The waiting update is installed (or older): its file can go.
            prefs.edit().remove("waitingVersion").remove("waitingFile").apply()
            updateDir(this).listFiles()?.forEach { it.delete() }
        }
    }

    private fun updateLoop() {
        try {
            Thread.sleep(FIRST_CHECK_MS)
            while (!destroyed) {
                val reached = try {
                    checkForUpdate()
                } catch (e: Exception) {
                    Log.w(TAG, "update check failed", e)
                    false
                }
                Thread.sleep(if (reached) CHECK_EVERY_MS else RETRY_MS)
            }
        } catch (_: InterruptedException) {
        }
    }

    /**
     * Installs a newer helper quietly in the background (Android 12 and later allow that for an
     * app updating itself). Nothing appears on the TV. If Android wants someone to confirm, the
     * helper only notes it, and its own screen offers "Install update" for the next time it's opened.
     */
    /** Returns false when the update server couldn't be reached (then it tries again sooner). */
    private fun checkForUpdate(): Boolean {
        val r = try {
            Updates.latest(BuildConfig.UPDATE_URL, "wake_helper")
        } catch (e: Exception) {
            Log.i(TAG, "couldn't check for updates: ${e.message}")
            return false
        }
        if (!Updates.isNewer(r.version, BuildConfig.VERSION_NAME)) return true
        val prefs = updatePrefs(this)
        val apk = try {
            Updates.download(r, updateDir(this))
        } catch (e: Exception) {
            if (prefs.getString("failedVersion", null) != r.version) {
                note("Couldn't download update ${r.version}: ${e.message}. It tries again later.")
                prefs.edit().putString("failedVersion", r.version).apply()
            }
            return false
        }
        prefs.edit().putString("waitingVersion", r.version).putString("waitingFile", apk.absolutePath).apply()
        installing = r.version
        Log.i(TAG, "installing update ${r.version}")
        try {
            Updates.install(this, apk, confirm = false)
        } catch (e: Exception) {
            installing = null
            note("Couldn't install update ${r.version}: ${e.message}")
        }
        return true
    }

    private fun installResult(status: Int, msg: String?) {
        val v = installing ?: updatePrefs(this).getString("waitingVersion", null) ?: "?"
        installing = null
        val prefs = updatePrefs(this)
        when (status) {
            // Normally the helper restarts as the new version before hearing this.
            android.content.pm.PackageInstaller.STATUS_SUCCESS -> {}
            android.content.pm.PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                if (prefs.getString("notedVersion", null) != v) {
                    note("Update $v downloaded; open the helper to install it.")
                    prefs.edit().putString("notedVersion", v).apply()
                }
            }
            android.content.pm.PackageInstaller.STATUS_FAILURE_ABORTED -> note("Update $v wasn't installed (cancelled).")
            else -> note("Update $v couldn't be installed: ${msg ?: "Android refused it"}.")
        }
    }

    /** Starts the helper, trying again (5 s, 10 s … up to a minute apart) until it runs or the service stops. */
    private fun startHelper() {
        var wait = 5_000L
        val version = runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull() ?: "?"
        while (!destroyed) {
            try {
                val h = WakeCore.start(java.io.File(filesDir, "helper").absolutePath, tvName(this), version)
                rw.write {
                    if (destroyed) {
                        WakeCore.stop(h)
                        return
                    }
                    handle = h
                }
                startError = null
                flushPending()
                updateBroadcasts()
                return
            } catch (e: Throwable) {
                startError = e.message ?: e.toString()
                Log.e(TAG, "helper didn't start; trying again in ${wait / 1000} s", e)
                try {
                    Thread.sleep(wait)
                } catch (_: InterruptedException) {
                    return
                }
                wait = (wait * 2).coerceAtMost(60_000L)
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Every start asks for the foreground again, not only the first (onCreate). Some TVs (TCL)
        // quietly refuse it to a start from the background, and Android can take it away later. The
        // next start, such as opening the app, then finds the service already made: without this
        // call Android waits 30 s for it and then ends the whole app.
        try {
            goForeground()
        } catch (e: Exception) {
            Log.w(TAG, "couldn't run in the foreground (start)", e)
        }
        // Android may have to start it again itself after stopping it (no intent then).
        val why = intent?.getStringExtra("why") ?: "restarted by Android"
        if (why == Intent.ACTION_BOOT_COMPLETED) note("The TV started.")
        else if (why == Intent.ACTION_MY_PACKAGE_REPLACED && !updatedNoted) note("The app was updated.")
        else if (intent == null) note("Android restarted the helper.")
        return START_STICKY
    }

    override fun onDestroy() {
        note("The helper was stopped.")
        destroyed = true
        updater?.interrupt()
        if (InstallReceiver.listener === onInstall) InstallReceiver.listener = null
        netCallback?.let { runCatching { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(it) } }
        screenReceiver?.let { runCatching { unregisterReceiver(it) } }
        rw.write {
            val h = handle
            handle = 0
            if (h != 0L) WakeCore.stop(h)
        }
        wifiLock?.let { if (it.isHeld) it.release() }
        wakeLock?.let { if (it.isHeld) it.release() }
        super.onDestroy()
    }

    private fun note(text: String) {
        if (use { WakeCore.note(it, text) } == null) {
            synchronized(pending) {
                pending.addLast(text)
                while (pending.size > 30) pending.removeFirst()
            }
        }
    }

    private fun flushPending() {
        val lines = synchronized(pending) { pending.toList().also { pending.clear() } }
        lines.forEach { t -> use { WakeCore.note(it, t) } }
    }

    private fun goForeground() {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Wake helper", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notify)
            .setContentTitle("Homeport Wake Helper")
            .setContentText("Ready to wake your PCs")
            .setContentIntent(open)
            .setOngoing(true)
            .build()
        val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        ServiceCompat.startForeground(this, 1, n, type)
    }

    // Held for as long as the helper runs: it must answer at any time, and a TV is always plugged in.
    @SuppressLint("WakelockTimeout")
    private fun holdLocks() {
        wakeLock = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "homeport:wakehelper")
            .apply { setReferenceCounted(false); acquire() }
        @Suppress("DEPRECATION")
        wifiLock = applicationContext.getSystemService(WifiManager::class.java)
            ?.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "homeport:wakehelper")
            ?.apply { setReferenceCounted(false); acquire() }
    }

    private fun updateBroadcasts() {
        val list = LocalNet.broadcasts(this) ?: ""
        use { WakeCore.setBroadcasts(it, list) }
    }

    private fun watchNetwork() {
        val cm = getSystemService(ConnectivityManager::class.java)
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                val caps = cm.getNetworkCapabilities(network)
                val how = when {
                    caps == null -> "the network"
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "a network cable"
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "Wi-Fi"
                    else -> "the network"
                }
                note("Connected to $how.")
                updateBroadcasts()
                use { WakeCore.networkChanged(it) }
            }

            override fun onLost(network: Network) {
                note("The network connection was lost.")
                updateBroadcasts()
            }

            override fun onLinkPropertiesChanged(network: Network, lp: LinkProperties) {
                updateBroadcasts()
            }
        }
        cm.registerDefaultNetworkCallback(cb)
        netCallback = cb
    }

    private fun watchScreen() {
        val r = object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                when (i.action) {
                    Intent.ACTION_SCREEN_OFF -> note("The TV went to standby (screen off).")
                    Intent.ACTION_SCREEN_ON -> note("The TV turned on (screen on).")
                }
            }
        }
        val f = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_SCREEN_ON)
        }
        ContextCompat.registerReceiver(this, r, f, ContextCompat.RECEIVER_NOT_EXPORTED)
        screenReceiver = r
    }
}
