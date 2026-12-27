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
import android.os.SystemClock
import android.widget.Toast
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import java.io.File
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/** One file on its way, as the screens and the notification see it. */
data class BoardItem(
    /** Unique per file, so Cancel knows which one it means. */
    val key: String,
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
    /** The files it was sent with (null for one from the PC). */
    val batch: Batch? = null,
) {
    val percent: Int get() = if (total > 0) (done * 100 / total).toInt() else 0
}

/** Files sent together: how they are doing, for whoever sent them. */
class Batch(val total: Int) {
    private val sentNames = mutableListOf<String>()
    private val troubles = mutableListOf<String>()
    /** Cancel was tapped: what hasn't gone yet stays here. */
    @Volatile var cancelled = false
    /** A screen shows how this goes, so no short messages on top. */
    @Volatile var watched = false

    @Synchronized fun sent(name: String) { sentNames.add(name) }
    /** One line for [files] files that didn't go. */
    @Synchronized fun failed(words: String, files: Int = 1) { troubles.add(words); unsaid += files - 1 }
    /** A file that stayed here because of a cancel: nothing to say about it. */
    @Synchronized fun skipped() { unsaid++ }
    private var unsaid = 0

    @get:Synchronized val sent: Int get() = sentNames.size
    @get:Synchronized val failures: List<String> get() = troubles.toList()
    @get:Synchronized val finished: Int get() = sentNames.size + troubles.size + unsaid
    val over: Boolean get() = finished >= total
    @get:Synchronized val onlyName: String? get() = sentNames.singleOrNull()
}

/**
 * What is on its way: one small object the screens read. No binding, no broadcasts;
 * the workers put, update and remove, and whoever watches gets told.
 */
object TransferBoard {
    private val items = mutableListOf<BoardItem>()
    private val listeners = mutableListOf<() -> Unit>()

    /** True while a Homeport screen is in front: a failure is then said in words, not in a notification. */
    @Volatile var appInFront = false

    /** Files chosen but not started yet, on top of those in [list]. */
    @Volatile var waiting = 0
        set(v) { field = v; tell() }

    @Synchronized fun observe(l: () -> Unit) { listeners.add(l) }
    @Synchronized fun stopObserving(l: () -> Unit) { listeners.remove(l) }
    @Synchronized fun list(): List<BoardItem> = items.toList()
    @Synchronized fun get(key: String): BoardItem? = items.firstOrNull { it.key == key }

    @Synchronized fun put(item: BoardItem) {
        val at = items.indexOfFirst { it.key == item.key }
        if (at >= 0) items[at] = item else items.add(item)
        tell()
    }

    @Synchronized fun progress(key: String, done: Long, total: Long) {
        val at = items.indexOfFirst { it.key == key }
        if (at >= 0) items[at] = items[at].copy(done = done, total = total)
        tell()
    }

    @Synchronized fun remove(key: String) {
        items.removeAll { it.key == key }
        tell()
    }

    /** A connection is about to be closed: from here on nobody can cancel over it. */
    @Synchronized fun removeAll(session: Long) {
        items.removeAll { it.session == session }
        tell()
    }

    /**
     * Stops a file, and with one the phone sends also those chosen with it that haven't gone yet.
     * Under the board's lock, because a file leaves the board before its connection is closed.
     */
    @Synchronized fun cancel(key: String) {
        val item = get(key) ?: return
        DevLog.i("files", "cancel asked: ${item.name}")
        item.batch?.cancelled = true
        Core.cancelTransfer(item.session, item.id)
    }

    /** Tells whoever watches to look again. */
    @Synchronized fun tell() { listeners.toList().forEach { it() } }
}

/** The words about files, in one place so the screens, the notification and the tests agree. */
object TransferWords {
    private fun files(n: Int) = if (n == 1) "1 file" else "$n files"

    fun sent(name: String, pc: String) = "Sent $name to $pc."
    fun sent(count: Int, pc: String) = "Sent ${files(count)} to $pc."
    fun saved(name: String, where: String) = "Saved $name in $where."
    fun saved(count: Int, where: String) = "Saved ${files(count)} in $where."
    fun cancelled(name: String) = "Cancelled $name."
    /** Cancelled with more chosen: says how far it got. */
    fun cancelled(sent: Int, total: Int) = "Cancelled. $sent of $total files were sent."

    /**
     * What to say when a file did not go through, from the core's detail.
     * No library words and no error numbers reach the person.
     */
    fun failure(name: String, incoming: Boolean, detail: String, pc: String): String {
        val d = detail.lowercase()
        val couldnt = if (incoming) "Couldn't save $name" else "Couldn't send $name"
        return when {
            d.startsWith("cancel") -> cancelled(name)
            d.contains("no space") || d.contains("enospc") || d.contains("enough space") ->
                "There isn't enough space on ${if (incoming) "the phone" else pc} for $name."
            d.contains("couldn't reach") -> "$couldnt: $pc can't be reached. Is it on, and is Homeport running?"
            isLost(detail) -> "$couldnt: the connection to $pc was lost."
            else -> "$couldnt: $detail"
        }
    }

    /** The connection broke, as opposed to something being wrong with this one file. */
    fun isLost(detail: String) = detail.lowercase().let {
        it.contains("connection") && (it.contains("lost") || it.contains("closed") || it.contains("reset") || it.contains("timed out"))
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
        private const val ACTION_SEND = "app.homeport.TRANSFER_SEND"
        private const val ACTION_FETCH = "app.homeport.TRANSFER_FETCH"
        private const val ACTION_CANCEL = "app.homeport.TRANSFER_CANCEL"
        private const val PROGRESS_ID = 0x5150
        private const val FAIL_ID = 0x5151
        private const val CHANNEL = "Files"
        /** How long a fetch keeps trying after the connection broke, counted from the last file that came through. */
        private const val RETRY_MS = 60_000L
        private const val RETRY_WAIT_MS = 2_000L
        /** The notification moves at most this often (Android drops faster updates). */
        private const val NOTE_MS = 500L

        /** Batches on their way to the service, by number (an intent can't carry the object). */
        private val batches = java.util.concurrent.ConcurrentHashMap<Int, Batch>()
        private val batchNo = AtomicInteger()

        /** Hands files to the service: they go on even when the screen that sent them is gone. */
        fun send(context: Context, pcId: String, pcName: String, uris: List<Uri>, watched: Boolean = false): Batch {
            val batch = Batch(uris.size).also { it.watched = watched }
            if (uris.isEmpty()) return batch
            val no = batchNo.incrementAndGet()
            batches[no] = batch
            val clip = ClipData("Homeport files", arrayOf("*/*"), ClipData.Item(uris[0]))
            uris.drop(1).forEach { clip.addItem(ClipData.Item(it)) }
            val i = Intent(context, TransferService::class.java)
                .setAction(ACTION_SEND)
                .putExtra("pcId", pcId)
                .putExtra("pcName", pcName)
                .putExtra("batch", no)
            i.clipData = clip
            try {
                // The files travel with leave to read them, so the service can open them after the screen is gone.
                ContextCompat.startForegroundService(context, Intent(i).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
            } catch (e: SecurityException) {
                // The other app gave no such leave. The service tries each file and says which it couldn't open.
                DevLog.w("files", "no leave to pass a file on: ${e.message}")
                ContextCompat.startForegroundService(context, i)
            }
            return batch
        }

        /** Files wait on this PC (Event.FilesWaiting): the service fetches them. */
        fun fetch(context: Context, pcId: String, pcName: String) {
            val i = Intent(context, TransferService::class.java)
                .setAction(ACTION_FETCH)
                .putExtra("pcId", pcId)
                .putExtra("pcName", pcName)
            ContextCompat.startForegroundService(context, i)
        }
    }

    private class Pending(val uri: Uri, val serial: Int, val batch: Batch)

    private lateinit var store: Store
    private val queue = TransferQueue<Pending>()
    private val serial = AtomicInteger()
    private val rounds = AtomicInteger()
    private val main = Handler(Looper.getMainLooper())
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onCreate() {
        super.onCreate()
        DevLog.init(this)
        store = Store(this)
        Core.watchNetwork(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val m = getSystemService(NotificationManager::class.java)
            // Quiet while files move; failures while the app is away get a normal one.
            m.createNotificationChannel(NotificationChannel(CHANNEL, "Files on their way", NotificationManager.IMPORTANCE_LOW))
            m.createNotificationChannel(
                NotificationChannel("$CHANNEL-alerts", "Files that didn't go", NotificationManager.IMPORTANCE_DEFAULT),
            )
        }
        cleanIncoming()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_SEND -> { foreground(); handleSend(intent) }
            ACTION_FETCH -> { foreground(); handleFetch(intent) }
            ACTION_CANCEL -> intent.getStringExtra("key")?.let { TransferBoard.cancel(it) }
        }
        if (queue.idle()) finish()
        return START_NOT_STICKY
    }

    /** Android allows this kind of work a few hours a day; when they are used up it must stop at once. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        DevLog.w("files", "Android's time for files is used up")
        TransferBoard.list().forEach { TransferBoard.cancel(it.key) }
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun foreground() = startForeground(PROGRESS_ID, progressNotification() ?: preparing())

    private fun handleSend(intent: Intent) {
        val pcId = intent.getStringExtra("pcId") ?: return
        val pcName = intent.getStringExtra("pcName") ?: "your PC"
        val uris = intent.clipData?.let { c -> (0 until c.itemCount).mapNotNull { c.getItemAt(it).uri } }.orEmpty()
        val batch = batches.remove(intent.getIntExtra("batch", 0)) ?: Batch(uris.size)
        if (uris.isEmpty()) return
        val fresh = queue.sendAdded(pcId, uris.map { Pending(it, serial.incrementAndGet(), batch) })
        TransferBoard.waiting = queue.waiting()
        if (fresh) sendWorker(pcId, pcName)
    }

    private fun handleFetch(intent: Intent) {
        val pcId = intent.getStringExtra("pcId") ?: return
        val pcName = intent.getStringExtra("pcName") ?: "your PC"
        // With a worker already on it, the queue makes sure these files get a round of their own.
        if (queue.fetchAdded(pcId)) fetchWorker(pcId, pcName)
    }

    /** Connects with one of the core's two ways for files. Goes straight to the PC's last known address; the lookup only fills gaps. */
    private fun open(pcId: String, connect: (client: Long) -> Long): Long {
        keepAwake()
        val client = Core.client(store)
        store.pcs().firstOrNull { it.id == pcId }?.addrs?.takeIf { it.isNotEmpty() }
            ?.let { runCatching { Core.seedAddrs(client, pcId, it) } }
        return connect(client)
    }

    /** Closes a connection; its files leave the board first, so nobody cancels over a closed one. */
    private fun close(session: Long) {
        if (session == 0L) return
        TransferBoard.removeAll(session)
        thread { runCatching { Core.disconnect(session) } }
    }

    // ------------------------------------------------------------- sending --

    private fun sendWorker(pcId: String, pcName: String): Thread = thread(name = "hp-send") {
        var session = 0L
        try {
            while (true) {
                val next = queue.sendNext(pcId) ?: break
                TransferBoard.waiting = queue.waiting()
                session = sendOne(pcId, pcName, session, next)
                TransferBoard.tell()   // also when the file never got onto the board
            }
        } catch (e: Exception) {
            DevLog.w("files", "sending stopped: $e")
        } finally {
            close(session)
            // Files that arrived while this worker was winding down get a fresh one.
            if (queue.sendDone(pcId)) sendWorker(pcId, pcName) else settle()
        }
    }

    /** Sends one file over [session], opened when it is 0. Returns the connection for the next file, 0 when it is gone. */
    private fun sendOne(pcId: String, pcName: String, session: Long, p: Pending): Long {
        if (p.batch.cancelled) {
            p.batch.skipped()
            sayBatch(p.batch, pcName)
            return session
        }
        val out = Files.open(this, p.uri)
        if (out == null) {
            trouble(p.batch, TransferWords.failure(p.uri.lastPathSegment?.substringAfterLast('/') ?: "a file", false, "it can't be opened on the phone.", pcName))
            sayBatch(p.batch, pcName)
            return session
        }
        val s = if (session != 0L) session else try {
            open(pcId) { Core.connectFiles(it, pcId) }
        } catch (e: Exception) {
            DevLog.w("files", "couldn't connect for sending: ${e.message}")
            Files.discard(out)
            // What waits behind it would only wait just as long for nothing: say it once, for all.
            val rest = queue.sendDrop(pcId)
            TransferBoard.waiting = queue.waiting()
            for ((batch, files) in (listOf(p) + rest).groupBy { it.batch }) {
                val what = if (files.size == 1) (if (batch === p.batch) out.name else "1 file") else "${files.size} files"
                trouble(batch, TransferWords.failure(what, false, e.message ?: "couldn't reach the PC", pcName), files.size)
            }
            return 0L
        }
        val key = "out-${p.serial}"
        val id = Core.sendFile(s, out.fd, out.name, out.size)
        TransferBoard.put(BoardItem(key, pcName, out.name, false, 0, out.size, s, id, p.batch))
        updateNotification(now = true)
        var done: Event.TransferDone? = null
        while (done == null) {
            when (val ev = Core.nextEvent(s, 1000)?.let { Event.parse(it) }) {
                is Event.Transfer -> if (ev.id == id) {
                    keepAwake()
                    TransferBoard.progress(key, ev.done, ev.total)
                    updateNotification()
                }
                is Event.TransferDone -> if (ev.id == id) done = ev
                else -> {}
            }
        }
        TransferBoard.remove(key)
        if (done.ok) p.batch.sent(out.name)
        else if (p.batch.cancelled && p.batch.total > 1) p.batch.skipped()
        else trouble(p.batch, TransferWords.failure(out.name, false, done.detail, pcName))
        sayBatch(p.batch, pcName)
        // A broken connection carries no more files: the next one opens a new one.
        if (!done.ok && TransferWords.isLost(done.detail)) { close(s); return 0L }
        return s
    }

    /** Once every file of a batch has had its turn: what went, in one short message. */
    private fun sayBatch(b: Batch, pcName: String) {
        if (!b.over) return
        val words = when {
            b.cancelled && b.total > 1 -> TransferWords.cancelled(b.sent, b.total)
            b.sent == 0 -> return
            else -> b.onlyName?.let { TransferWords.sent(it, pcName) } ?: TransferWords.sent(b.sent, pcName)
        }
        DevLog.i("files", words)
        if (!b.watched) toast(words)
    }

    /** Something of a batch didn't go. */
    private fun trouble(b: Batch, words: String, files: Int = 1) {
        b.failed(words, files)
        if (b.watched) DevLog.i("files", words) else sayTrouble(words)
    }

    // ------------------------------------------------------------- fetching --

    private fun fetchWorker(pcId: String, pcName: String): Thread = thread(name = "hp-fetch") {
        try {
            fetchAll(pcId, pcName)
        } catch (e: Exception) {
            DevLog.w("files", "fetching stopped: $e")
        } finally {
            // More files were told of while this worker ran: give them a round.
            if (queue.fetchDone(pcId)) fetchWorker(pcId, pcName) else settle()
        }
    }

    /**
     * Fetches until the PC has nothing left. When the connection breaks it tries again
     * for a while: the PC keeps a file that was cut off and offers it anew.
     */
    private fun fetchAll(pcId: String, pcName: String) {
        val cut = linkedSetOf<String>()   // cut off and not here yet
        var since = 0L
        while (true) {
            val round = fetchRound(pcId, pcName, cut)
            if (round == Round.DONE) break
            val now = SystemClock.elapsedRealtime()
            if (since == 0L || round == Round.SOME) since = now
            if (now - since > RETRY_MS) {
                if (cut.isEmpty()) cut.add("the files waiting on $pcName")
                break
            }
            Thread.sleep(RETRY_WAIT_MS)
        }
        cut.forEach { sayTrouble(TransferWords.failure(it, true, "the connection was lost", pcName)) }
    }

    /** How a round ended: the PC had no more; it broke after some files came; it broke before any did. */
    private enum class Round { DONE, SOME, NONE }

    private fun fetchRound(pcId: String, pcName: String, cut: MutableSet<String>): Round {
        val folder = File(cacheDir, "incoming/${rounds.incrementAndGet()}").apply { mkdirs() }
        val session = try {
            open(pcId) { Core.fetchFiles(it, pcId, folder.absolutePath) }
        } catch (e: Exception) {
            DevLog.w("files", "couldn't connect for fetching: ${e.message}")
            folder.deleteRecursively()
            return Round.NONE
        }
        val saved = mutableListOf<Pair<String, String>>()   // name and place, not said yet
        fun saySaved() {
            if (saved.isEmpty()) return
            val (name, where) = saved[0]
            val words = if (saved.size == 1) TransferWords.saved(name, where) else TransferWords.saved(saved.size, where)
            saved.clear()
            DevLog.i("files", words)
            toast(words)
        }
        val open = HashSet<Int>()
        var some = false
        try {
            while (true) {
                val bytes = Core.nextEvent(session, 400)
                if (bytes == null) {
                    // A quiet moment between files: say what came. The PC itself ends the round.
                    if (open.isEmpty()) saySaved()
                    continue
                }
                when (val ev = Event.parse(bytes)) {
                    is Event.Transfer -> {
                        keepAwake()
                        val first = open.add(ev.id)
                        TransferBoard.put(BoardItem("in-$session-${ev.id}", pcName, ev.name, true, ev.done, ev.total, session, ev.id))
                        updateNotification(now = first)
                    }
                    is Event.TransferDone -> {
                        open.remove(ev.id)
                        when {
                            ev.ok -> {
                                keepAwake()
                                cut.remove(ev.name)
                                some = true
                                runCatching { Files.saveToDownloads(this, ev.detail, ev.name) }
                                    .onSuccess { saved.add(ev.name to it) }
                                    .onFailure { sayTrouble(TransferWords.failure(ev.name, true, it.message ?: "Android didn't take it", pcName)) }
                            }
                            TransferWords.isLost(ev.detail) -> cut.add(ev.name)
                            else -> { cut.remove(ev.name); sayTrouble(TransferWords.failure(ev.name, true, ev.detail, pcName)) }
                        }
                        TransferBoard.remove("in-$session-${ev.id}")
                        updateNotification(now = true)
                    }
                    is Event.Closed -> return if (ev.reason.isEmpty()) Round.DONE else if (some) Round.SOME else Round.NONE
                    else -> {}
                }
            }
        } finally {
            saySaved()
            close(session)
            folder.deleteRecursively()
        }
    }

    // ---------------------------------------------------------- shared bits --

    /** Keeps the phone from dozing off for the next ten seconds; called again as long as something moves. */
    @Synchronized private fun keepAwake() {
        val lock = wakeLock ?: getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "homeport:files")
            .apply { setReferenceCounted(false) }
            .also { wakeLock = it }
        lock.acquire(10_000)
    }

    /** A file didn't go: a short message, and a notification when Homeport isn't in front. */
    private fun sayTrouble(words: String) {
        DevLog.i("files", words)
        toast(words)
        if (TransferBoard.appInFront) return
        val n = NotificationCompat.Builder(this, "$CHANNEL-alerts")
            .setSmallIcon(android.R.drawable.stat_sys_warning)
            .setContentTitle("Homeport files")
            .setContentText(words)
            .setStyle(NotificationCompat.BigTextStyle().bigText(words))
            .setAutoCancel(true)
            .setContentIntent(openApp())
            .build()
        getSystemService(NotificationManager::class.java).notify(FAIL_ID, n)
    }

    private fun toast(text: String) {
        main.post { Toast.makeText(this, text, Toast.LENGTH_LONG).show() }
    }

    private fun openApp(): PendingIntent = PendingIntent.getActivity(
        this, 0,
        // As from the launcher: brings back what is open instead of starting over.
        packageManager.getLaunchIntentForPackage(packageName) ?: Intent(this, MainActivity::class.java),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    private var notedAt = 0L

    /** Refreshes the notification, at most twice a second unless [now]. */
    @Synchronized private fun updateNotification(now: Boolean = false) {
        val t = SystemClock.elapsedRealtime()
        if (!now && t - notedAt < NOTE_MS) return
        notedAt = t
        getSystemService(NotificationManager::class.java).notify(PROGRESS_ID, progressNotification() ?: preparing())
    }

    /** The file on its way with a progress bar and Cancel, or null when there is none right now. */
    private fun progressNotification(): Notification? {
        val items = TransferBoard.list()
        val item = items.firstOrNull() ?: return null
        val more = items.size - 1 + TransferBoard.waiting
        val cancel = PendingIntent.getService(
            this, item.key.hashCode(),
            Intent(this, TransferService::class.java).setAction(ACTION_CANCEL).putExtra("key", item.key),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return progress()
            .setContentTitle(item.name)
            .setContentText((if (item.incoming) "From ${item.pcName}" else "To ${item.pcName}") + if (more > 0) " (+$more)" else "")
            .setProgress(100, item.percent, item.total <= 0)
            .addAction(0, "Cancel", cancel)
            .build()
    }

    private fun preparing(): Notification = progress().setContentTitle("Homeport files").setProgress(0, 0, true).build()

    private fun progress() = NotificationCompat.Builder(this, CHANNEL)
        .setSmallIcon(android.R.drawable.stat_sys_download)
        .setOngoing(true)
        .setOnlyAlertOnce(true)
        .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        .setContentIntent(openApp())

    /** Folders left behind by an earlier run that was cut off. */
    private fun cleanIncoming() {
        File(cacheDir, "incoming").listFiles()?.forEach { it.deleteRecursively() }
    }

    /** A worker is done. New files are taken in on the main thread too, so none can slip in between looking and stopping. */
    private fun settle() { main.post { if (queue.idle()) finish() } }

    private fun finish() {
        TransferBoard.waiting = 0
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        wakeLock?.takeIf { it.isHeld }?.release()
        super.onDestroy()
    }
}
