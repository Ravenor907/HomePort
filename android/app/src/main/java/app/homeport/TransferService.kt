package app.homeport

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.widget.Toast
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import java.io.File
import kotlin.concurrent.thread

/** One file on its way, as the screens and the notification see it. */
data class BoardItem(
    /** Unique per file (PC, direction, pick number), so Cancel knows which file it means. */
    val key: String,
    val pcId: String,
    val pcName: String,
    val name: String,
    /** True when the PC sends (incoming), false when the phone sends. */
    val incoming: Boolean,
    val done: Long,
    val total: Long,
    /** The connection carrying this file, so it can be cancelled. */
    val session: Long,
    /** The file's transfer id on that connection. */
    val id: Int,
)

/**
 * What is on its way: one small object the screens read. No binding, no broadcasts;
 * the workers put, update and remove, and whoever watches gets told.
 */
object TransferBoard {
    private val items = mutableListOf<BoardItem>()
    private val listeners = mutableListOf<() -> Unit>()

    /** True while a Homeport screen is in front: a failure is then said in words, not in a notification. */
    @Volatile var appInFront = false

    @Synchronized fun observe(l: () -> Unit) { listeners.add(l) }
    @Synchronized fun stopObserving(l: () -> Unit) { listeners.remove(l) }
    @Synchronized fun list(): List<BoardItem> = items.toList()
    @Synchronized fun get(key: String): BoardItem? = items.firstOrNull { it.key == key }

    @Synchronized fun put(item: BoardItem) {
        val at = items.indexOfFirst { it.key == item.key }
        if (at >= 0) items[at] = item else items.add(item)
        changed()
    }

    @Synchronized fun progress(key: String, done: Long, total: Long) {
        val at = items.indexOfFirst { it.key == key }
        if (at >= 0) items[at] = items[at].copy(done = done, total = total)
        changed()
    }

    @Synchronized fun remove(key: String) {
        items.removeAll { it.key == key }
        changed()
    }

    /**
     * Words about files that finished, newest last. The board is about files on their
     way; this small tail lets a screen that stayed open (ShareActivity) hear what went
     * and what didn't. Capped, so it never grows without end.
     */
    private val finished = mutableListOf<Pair<String, Boolean>>()

    @Synchronized fun noteFinished(words: String, ok: Boolean) {
        finished.add(words to ok)
        while (finished.size > 50) finished.removeAt(0)
    }

    @Synchronized fun takeFinished(): List<Pair<String, Boolean>> {
        val out = finished.toList()
        finished.clear()
        return out
    }

    private fun changed() { listeners.toList().forEach { it() } }
}

/** The words about files, in one place so the screens, the notification and the tests agree. */
object TransferWords {
    fun sent(name: String) = "Sent $name to PC."
    fun saved(name: String) = "Saved $name in Downloads/Homeport."
    fun cancelled(name: String) = "Cancelled $name."
    fun noSpace(name: String) = "There isn't enough space on the phone for $name."
    fun lostSend(name: String) = "Couldn't send $name: the connection to PC was lost."
    fun lostFetch(name: String) = "Couldn't save $name: the connection to PC was lost."

    /**
     * What to say when a file did not go through, from the core's plain-words detail.
     * No library words and no error numbers reach the person.
     */
    fun failure(name: String, incoming: Boolean, detail: String): String {
        val d = detail.lowercase()
        return when {
            d.contains("cancel") -> cancelled(name)
            d.contains("space") -> noSpace(name)
            d.contains("connection") || d.contains("lost") -> if (incoming) lostFetch(name) else lostSend(name)
            incoming -> "Couldn't save $name: $detail"
            else -> "Couldn't send $name: $detail"
        }
    }
}

/**
 * Sends and fetches files on connections of their own, never on the remote-control
 * session, so a file finishes when the session ends or the app is not in front.
 * One worker per PC and direction, one file after the other; files added meanwhile
 * go along. It stops itself when nothing is left.
 */
class TransferService : Service() {
    companion object {
        const val ACTION_SEND = "app.homeport.TRANSFER_SEND"
        const val ACTION_FETCH = "app.homeport.TRANSFER_FETCH"
        const val ACTION_CANCEL = "app.homeport.TRANSFER_CANCEL"
        private const val PROGRESS_ID = 0x5150
        private const val FAIL_ID = 0x5151
        private const val CHANNEL = "Files"

        /** Hands files to the service: they go on even when the session ends meanwhile. */
        fun send(context: Context, pcId: String, pcName: String, uris: List<Uri>) {
            if (uris.isEmpty()) return
            val i = Intent(context, TransferService::class.java)
                .setAction(ACTION_SEND)
                .putExtra("pcId", pcId)
                .putExtra("pcName", pcName)
            // The uris travel with a read grant, so the service can open them after the screen is gone.
            val clip = ClipData("Homeport files", arrayOf(Intent.EXTRA_STREAM), ClipData.Item(uris[0]))
            uris.drop(1).forEach { clip.addItem(ClipData.Item(it)) }
            i.clipData = clip
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            ContextCompat.startForegroundService(context, i)
        }

        /** Says files wait on this PC (Event.FilesWaiting); the service fetches them. */
        fun fetch(context: Context, pcId: String, pcName: String) {
            val i = Intent(context, TransferService::class.java)
                .setAction(ACTION_FETCH)
                .putExtra("pcId", pcId)
                .putExtra("pcName", pcName)
            ContextCompat.startForegroundService(context, i)
        }

        /** Cancels the file with this key (the notification's Cancel and the pill's both land here). */
        fun cancel(context: Context, key: String) {
            val i = Intent(context, TransferService::class.java)
                .setAction(ACTION_CANCEL)
                .putExtra("key", key)
            ContextCompat.startForegroundService(context, i)
        }
    }

    private data class Pending(val uri: Uri, val serial: Int)

    private lateinit var store: Store
    private val queue = TransferQueue<Pending>()
    private val serial = java.util.concurrent.atomic.AtomicInteger()
    private val folderSerial = java.util.concurrent.atomic.AtomicInteger()
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onCreate() {
        super.onCreate()
        DevLog.init(this)
        store = Store(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val m = getSystemService(NotificationManager::class.java)
            // Quiet while files move; failures while the app is away get a normal one.
            m.createNotificationChannel(NotificationChannel(CHANNEL, "Files", NotificationManager.IMPORTANCE_LOW))
            m.createNotificationChannel(
                NotificationChannel("$CHANNEL-alerts", "Files alerts", NotificationManager.IMPORTANCE_DEFAULT),
            )
        }
        cleanIncoming()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_SEND -> handleSend(intent)
            ACTION_FETCH -> handleFetch(intent)
            ACTION_CANCEL -> handleCancel(intent)
        }
        return START_NOT_STICKY
    }

    private fun handleSend(intent: Intent) {
        val pcId = intent.getStringExtra("pcId") ?: return
        val pcName = intent.getStringExtra("pcName") ?: "your PC"
        val uris = intent.clipData?.let { c -> (0 until c.itemCount).mapNotNull { c.getItemAt(it).uri } }.orEmpty()
        if (uris.isEmpty()) return
        startForeground(PROGRESS_ID, preparing())
        val items = uris.map { Pending(it, serial.incrementAndGet()) }
        if (queue.sendAdded(pcId, items)) thread(name = "hp-send-$pcId") { sendWorker(pcId, pcName) }
    }

    private fun handleFetch(intent: Intent) {
        val pcId = intent.getStringExtra("pcId") ?: return
        val pcName = intent.getStringExtra("pcName") ?: "your PC"
        startForeground(PROGRESS_ID, preparing())
        // A worker already running or winding down: the queue makes sure the files
        // still get a round of their own.
        if (queue.fetchAdded(pcId)) thread(name = "hp-fetch-$pcId") { fetchWorker(pcId, pcName) }
    }

    private fun handleCancel(intent: Intent) {
        val key = intent.getStringExtra("key") ?: return
        val item = TransferBoard.get(key) ?: return
        DevLog.i("files", "cancel asked: ${item.name}")
        // The pill's Cancel arrives through startForegroundService, which expects a
        // startForeground in return; re-post what is already showing so nothing blinks.
        runCatching { startForeground(PROGRESS_ID, progressNotification() ?: preparing()) }
        Core.cancelTransfer(item.session, item.id)
    }

    // ------------------------------------------------------------- sending --

    private fun sendWorker(pcId: String, pcName: String) {
        DevLog.i("files", "send worker to $pcName up")
        var session = 0L
        var unreachable = false
        try {
            while (true) {
                val next = queue.sendNext(pcId) ?: break
                val s = sendOne(pcId, pcName, session, next)
                when {
                    s < 0 -> { unreachable = true; break }   // the PC is not reachable: say so for the rest below
                    s != session -> session = s
                }
            }
            if (unreachable) {
                // The files still waiting never reached the PC: say so, one by one.
                val rest = queue.sendDrop(pcId)
                for (p in rest) {
                    val name = Files.open(this, p.uri)?.let { Files.discard(it); it.name }
                        ?: p.uri.lastPathSegment ?: "file"
                    reportFailure(name, false, "the PC could not be reached")
                }
            }
        } finally {
            if (session > 0) thread { Core.disconnect(session) }
            // Files that arrived while this worker was winding down get a fresh one.
            if (queue.sendDone(pcId)) thread(name = "hp-send-$pcId") { sendWorker(pcId, pcName) }
            val idle = queue.idle()
            DevLog.i("files", "send worker to $pcName done (idle=$idle)")
            if (idle) finish()
        }
    }

    /**
     * Sends one file over [session] (opened on demand); returns the session, or -1
     * when the PC could not be reached at all.
     */
    private fun sendOne(pcId: String, pcName: String, session: Long, p: Pending): Long {
        val out = Files.open(this, p.uri)
        if (out == null) {
            reportFailure(p.uri.lastPathSegment ?: "file", false, "the file couldn't be opened on the phone")
            return session
        }
        var s = session
        if (s <= 0) {
            s = try {
                val client = Core.client(store)
                store.pcs().firstOrNull { it.id == pcId }?.addrs?.takeIf { it.isNotEmpty() }
                    ?.let { runCatching { Core.seedAddrs(client, pcId, it) } }
                Core.connectFiles(client, pcId)
            } catch (e: Exception) {
                DevLog.w("files", "connectFiles failed: ${e.message}")
                Files.discard(out)
                reportFailure(out.name, false, e.message ?: "the PC could not be reached")
                return -1L
            }
        }
        val key = "$pcId-out-${p.serial}"
        val id = Core.sendFile(s, out.fd, out.name, out.size)
        TransferBoard.put(BoardItem(key, pcId, pcName, out.name, false, 0, out.size, s, id))
        updateNotification()
        // Wait for this file to be said; a files connection carries nothing else.
        var done: Event.TransferDone? = null
        var lost = false
        while (done == null && !lost) {
            val ev = Core.nextEvent(s, 200)?.let { Event.parse(it) } ?: continue
            when (ev) {
                is Event.Transfer -> {
                    moved()
                    TransferBoard.progress(key, ev.done, ev.total)
                    updateNotification()
                }
                is Event.TransferDone -> if (ev.id == id) done = ev
                is Event.Closed -> lost = true
                else -> {}
            }
        }
        TransferBoard.remove(key)
        if (done == null) {
            // The connection went while the file was under way: it can't finish, and the
            // next file of the queue should reach for a fresh one.
            DevLog.w("files", "connection lost while sending ${out.name}")
            thread { runCatching { Core.disconnect(s) } }
            report(TransferWords.lostSend(out.name), false)
            updateNotification()
            return 0
        }
        val words = when {
            done.ok && !done.incoming -> TransferWords.sent(done.name)
            done.ok -> TransferWords.saved(done.name)
            else -> TransferWords.failure(done.name, done.incoming, done.detail)
        }
        report(words, done.ok)
        updateNotification()
        return s
    }

    // ------------------------------------------------------------- fetching --

    private fun fetchWorker(pcId: String, pcName: String) {
        DevLog.i("files", "fetch worker for $pcName up")
        try {
            fetchRounds(pcId, pcName)
        } finally {
            // More files were asked for while this worker ran: give them a round.
            if (queue.fetchDone(pcId)) thread(name = "hp-fetch-$pcId") { fetchWorker(pcId, pcName) }
            val idle = queue.idle()
            DevLog.i("files", "fetch worker for $pcName done (idle=$idle)")
            if (idle) finish()
        }
    }

    /**
     * Fetch rounds until the PC is done or a minute of trying has passed. Every round
     * gets its own folder; the PC keeps a file that was under way when a connection
     * was lost, so the next round picks it up again.
     */
    private fun fetchRounds(pcId: String, pcName: String) {
        var lostAt = 0L
        // Files whose connection was lost mid-way: said only if the rounds run out.
        val held = mutableListOf<String>()
        while (true) {
            val folder = File(cacheDir, "incoming/${folderSerial.incrementAndGet()}")
            folder.mkdirs()
            val session = try {
                val client = Core.client(store)
                store.pcs().firstOrNull { it.id == pcId }?.addrs?.takeIf { it.isNotEmpty() }
                    ?.let { runCatching { Core.seedAddrs(client, pcId, it) } }
                Core.fetchFiles(client, pcId, folder.absolutePath)
            } catch (e: Exception) {
                DevLog.w("files", "fetchFiles failed: ${e.message}")
                if (lostAt == 0L) lostAt = System.currentTimeMillis()
                if (System.currentTimeMillis() - lostAt > 60_000) {
                    sayHeld(held, pcName)
                    break
                }
                Thread.sleep(2000)
                continue
            }
            val outcome = pumpFetch(session, pcId, pcName, held)
            thread { runCatching { Core.disconnect(session) } }
            runCatching { folder.deleteRecursively() }
            when (outcome) {
                FetchOutcome.DONE -> { held.clear(); break }
                else -> {
                    if (lostAt == 0L) lostAt = System.currentTimeMillis()
                    if (System.currentTimeMillis() - lostAt > 60_000) {
                        sayHeld(held, pcName)
                        break
                    }
                    Thread.sleep(2000)
                }
            }
        }
    }

    private fun sayHeld(held: List<String>, pcName: String) {
        if (held.isEmpty()) report(TransferWords.lostFetch("the files waiting on $pcName"), false)
        else held.forEach { report(TransferWords.lostFetch(it), false) }
    }

    private enum class FetchOutcome { DONE, AGAIN }

    /** Reads one fetch connection until it ends; says every file as it finishes. */
    private fun pumpFetch(session: Long, pcId: String, pcName: String, held: MutableList<String>): FetchOutcome {
        var retry = false
        var seenAny = false
        var quiet = 0
        while (true) {
            val bytes = Core.nextEvent(session, 200)
            if (bytes == null) {
                // Every file is done and nothing new arrives for a moment: the round is over.
                // Ending here instead of waiting out the PC's own grace wait keeps the fetch
                // folder gone promptly. A file asked for around this moment is not lost: the
                // queue hands it to a fresh round (see TransferQueue.fetchDone).
                if (seenAny && !retry && held.isEmpty() && ++quiet >= 2) return FetchOutcome.DONE
                continue
            }
            quiet = 0
            val ev = Event.parse(bytes) ?: continue
            when (ev) {
                is Event.Transfer -> {
                    seenAny = true
                    moved()
                    val key = "$pcId-in-${ev.id}"
                    TransferBoard.put(BoardItem(key, pcId, pcName, ev.name, true, ev.done, ev.total, session, ev.id))
                    updateNotification()
                }
                is Event.TransferDone -> {
                    seenAny = true
                    TransferBoard.remove("$pcId-in-${ev.id}")
                    if (ev.ok) {
                        held.remove(ev.name)
                        val r = runCatching { Files.saveToDownloads(this, ev.detail, ev.name) }
                        report(r.fold({ TransferWords.saved(ev.name) }, { "Couldn't save ${ev.name}: ${it.message}" }), r.isSuccess)
                    } else if (ev.detail.contains("connection", true) || ev.detail.contains("lost", true)) {
                        // The PC keeps this file; the next round fetches it again.
                        retry = true
                        held.add(ev.name)
                    } else {
                        report(TransferWords.failure(ev.name, true, ev.detail), false)
                    }
                    updateNotification()
                }
                is Event.Closed -> {
                    if (ev.reason.isEmpty() && !retry) return FetchOutcome.DONE
                    retry = true
                    return FetchOutcome.AGAIN
                }
                else -> {}
            }
        }
    }

    // ---------------------------------------------------------- shared bits --

    /** Bytes moved: the wake lock is held while they move and lets go 10 s after they stop. */
    private fun moved() {
        val wl = wakeLock ?: getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "homeport:files")
            .apply { setReferenceCounted(false) }
            .also { wakeLock = it }
        // Restarting the window is the only way to be sure it runs from the last byte, not the first.
        if (wl.isHeld) wl.release()
        wl.acquire(10_000)
    }

    /** Says the outcome: in words while the app is in front; a failure while it is not gets a notification. */
    private fun report(words: String, ok: Boolean) {
        DevLog.i("files", words)
        TransferBoard.noteFinished(words, ok)
        toast(words)
        if (!ok && !TransferBoard.appInFront) {
            val i = openApp()
            val n = NotificationCompat.Builder(this, "$CHANNEL-alerts")
                .setSmallIcon(android.R.drawable.stat_sys_warning)
                .setContentTitle(words)
                .setAutoCancel(true)
                .setContentIntent(i)
                .build()
            getSystemService(NotificationManager::class.java).notify(FAIL_ID, n)
        }
    }

    private fun reportFailure(name: String, incoming: Boolean, detail: String) =
        report(TransferWords.failure(name, incoming, detail), false)

    private fun toast(text: String) {
        // A toast needs a thread with a Looper; the workers are bare threads, so hand it to the main one.
        Handler(Looper.getMainLooper()).post { Toast.makeText(this, text, Toast.LENGTH_LONG).show() }
    }

    private fun openApp(): PendingIntent = PendingIntent.getActivity(
        this, 0, Intent(this, MainActivity::class.java),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    /** The quiet notification while files move: the name, a progress bar and Cancel. */
    private fun updateNotification() {
        val m = getSystemService(NotificationManager::class.java)
        val n = progressNotification()
        if (n == null) {
            m.cancel(PROGRESS_ID)
            return
        }
        m.notify(PROGRESS_ID, n)
    }

    /** What the progress notification shows right now, or null when nothing is on its way. */
    private fun progressNotification(): Notification? {
        val items = TransferBoard.list()
        if (items.isEmpty()) return null
        val it = items.first()
        val more = items.size - 1
        val dir = if (it.incoming) "Getting from ${it.pcName}…" else "Sending to ${it.pcName}…"
        val cancel = PendingIntent.getService(
            this, it.key.hashCode(),
            Intent(this, TransferService::class.java).setAction(ACTION_CANCEL).putExtra("key", it.key),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle(it.name)
            .setContentText(dir + if (more > 0) " (+$more more)" else "")
            .setOngoing(true)
            .setProgress(if (it.total > 0) 100 else 0, if (it.total > 0) ((it.done * 100 / it.total).toInt()) else 0, it.total <= 0)
            .setContentIntent(openApp())
            .addAction(0, "Cancel", cancel)
            .build()
    }

    private fun preparing(): Notification = NotificationCompat.Builder(this, CHANNEL)
        .setSmallIcon(android.R.drawable.stat_sys_download)
        .setContentTitle("Homeport files")
        .setOngoing(true)
        .build()

    /** Removes folders left behind by earlier runs; called when nothing is on its way. */
    private fun cleanIncoming() {
        val dir = File(cacheDir, "incoming")
        runCatching { dir.listFiles()?.forEach { it.deleteRecursively() } }
    }

    /** Nothing is on its way any more: drop the notification, the wake lock and the service. */
    private fun finish() {
        getSystemService(NotificationManager::class.java).cancel(PROGRESS_ID)
        cleanIncoming()
        wakeLock?.takeIf { it.isHeld }?.release()
        wakeLock = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        wakeLock?.takeIf { it.isHeld }?.release()
        wakeLock = null
        super.onDestroy()
    }
}