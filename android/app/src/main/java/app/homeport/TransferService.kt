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
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/** One file on its way, as the screens and the notification see it. */
data class BoardItem(
    val pcName: String,
    val name: String,
    /** True when the PC sends it. */
    val incoming: Boolean,
    val done: Long,
    val total: Long,
    /** The connection carrying it and its number there: together they say which file it is. */
    val session: Long,
    val id: Int,
    /** How many files chosen with it still wait. */
    val more: Int = 0,
    /** The files it was sent with (null for one from the PC). */
    val batch: Batch? = null,
) {
    val percent: Int get() = if (total > 0) (done * 100 / total).toInt() else 0
    fun same(o: BoardItem) = session == o.session && id == o.id
}

/** Files sent together: how they are doing, for whoever sent them. */
class Batch(val total: Int) {
    val sent = CopyOnWriteArrayList<String>()
    /** What went wrong, in words for the person. */
    val troubles = CopyOnWriteArrayList<String>()
    /** Cancel was tapped: what hasn't gone yet stays here. */
    @Volatile var cancelled = false
    /** A screen shows how this goes, so no short messages on top. */
    @Volatile var watched = false
    /** Every file had its turn. */
    @Volatile var over = false
}

/** What is on its way: who carries it puts it here, the screens look and get told when it changes. */
object TransferBoard {
    private val items = mutableListOf<BoardItem>()
    private val listeners = mutableListOf<() -> Unit>()

    /** A Homeport screen is in front: no notification needed when something goes wrong. */
    @Volatile var appInFront = false

    @Synchronized fun observe(l: () -> Unit) { listeners.add(l) }
    @Synchronized fun stopObserving(l: () -> Unit) { listeners.remove(l) }
    @Synchronized fun list(): List<BoardItem> = items.toList()

    @Synchronized fun put(item: BoardItem) {
        val at = items.indexOfFirst { it.same(item) }
        if (at >= 0) items[at] = item else items.add(item)
        tell()
    }

    /** Takes off a file, or without [id] everything on a connection that is about to be closed. */
    @Synchronized fun remove(session: Long, id: Int? = null) {
        items.removeAll { it.session == session && (id == null || it.id == id) }
        tell()
    }

    /**
     * Stops a file, and with one the phone sends also those chosen with it that haven't gone yet.
     * Only for files still on the board: they leave it before their connection is closed.
     */
    @Synchronized fun cancel(session: Long, id: Int) {
        val item = items.firstOrNull { it.session == session && it.id == id } ?: return
        item.batch?.cancelled = true
        Core.cancelTransfer(session, id)
    }

    @Synchronized fun tell() { listeners.toList().forEach { it() } }
}

/** The words about files, in one place so the screens, the notification and the tests agree. */
object TransferWords {
    private fun what(names: List<String>) = names.singleOrNull() ?: "${names.size} files"

    fun sent(names: List<String>, pc: String) = "Sent ${what(names)} to $pc."
    fun saved(names: List<String>, where: String) = "Saved ${what(names)} in $where."
    /** Cancelled with more chosen: says how far it got. */
    fun cancelled(sent: Int, total: Int) = "Cancelled. $sent of $total files were sent."

    /** What to say when a file did not go through, from the core's detail: no library words, no error numbers. */
    fun failure(name: String, incoming: Boolean, detail: String, pc: String): String {
        val d = detail.lowercase()
        val couldnt = if (incoming) "Couldn't save $name" else "Couldn't send $name"
        return when {
            d.startsWith("cancel") -> "Cancelled $name."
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
 * Sends and fetches files on connections of their own, so they finish when the session
 * ends or the app is not in front. One thing after the other in each direction; it stops
 * itself when nothing is left.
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
        private val batches = ConcurrentHashMap<Int, Batch>()
        private val batchNo = AtomicInteger()

        private fun intent(context: Context, action: String, pcId: String, pcName: String) =
            Intent(context, TransferService::class.java).setAction(action).putExtra("pcId", pcId).putExtra("pcName", pcName)

        /** Hands files to the service: they go on even when the screen that sent them is gone. */
        fun send(context: Context, pcId: String, pcName: String, uris: List<Uri>, watched: Boolean = false): Batch {
            val batch = Batch(uris.size).also { it.watched = watched }
            if (uris.isEmpty()) return batch
            val no = batchNo.incrementAndGet()
            batches[no] = batch
            val i = intent(context, ACTION_SEND, pcId, pcName).putExtra("batch", no)
            i.clipData = ClipData("Homeport files", arrayOf("*/*"), ClipData.Item(uris[0]))
                .apply { uris.drop(1).forEach { addItem(ClipData.Item(it)) } }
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
        fun fetch(context: Context, pcId: String, pcName: String) =
            ContextCompat.startForegroundService(context, intent(context, ACTION_FETCH, pcId, pcName))
    }

    private lateinit var store: Store
    private val sending = Executors.newSingleThreadExecutor()
    private val fetching = Executors.newSingleThreadExecutor()
    private val rounds = AtomicInteger()
    private val main = Handler(Looper.getMainLooper())
    /** What the two still have to do; counted on the main thread only, so nothing new can slip in while it stops. */
    private var jobs = 0
    /** Stopping names the last start, so Android keeps the service when another is already on its way. */
    private var lastStart = 0
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onCreate() {
        super.onCreate()
        DevLog.init(this)
        store = Store(this)
        Core.watchNetwork(this)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val m = getSystemService(NotificationManager::class.java)
            // Quiet while files move; one that didn't go while the app is away gets a normal one.
            m.createNotificationChannel(NotificationChannel(CHANNEL, "Files on their way", NotificationManager.IMPORTANCE_LOW))
            m.createNotificationChannel(
                NotificationChannel("$CHANNEL-alerts", "Files that didn't go", NotificationManager.IMPORTANCE_DEFAULT),
            )
        }
        // Left behind by an earlier run that was cut off.
        File(cacheDir, "incoming").listFiles()?.forEach { it.deleteRecursively() }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val pcId = intent?.getStringExtra("pcId").orEmpty()
        val pcName = intent?.getStringExtra("pcName").orEmpty()
        when (intent?.action) {
            ACTION_SEND -> {
                val uris = intent.clipData?.let { c -> (0 until c.itemCount).mapNotNull { c.getItemAt(it).uri } }.orEmpty()
                val batch = batches.remove(intent.getIntExtra("batch", 0)) ?: Batch(uris.size)
                work(sending) { sendAll(pcId, pcName, uris, batch) }
            }
            ACTION_FETCH -> work(fetching) { fetchAll(pcId, pcName) }
            ACTION_CANCEL -> TransferBoard.cancel(intent.getLongExtra("session", 0), intent.getIntExtra("id", 0))
        }
        lastStart = startId
        if (jobs == 0) stopSelf(lastStart)
        return START_NOT_STICKY
    }

    private fun work(on: ExecutorService, what: () -> Unit) {
        startForeground(PROGRESS_ID, notification())
        jobs++
        on.execute {
            runCatching(what).onFailure { DevLog.w("files", "stopped: $it") }
            main.post { if (--jobs == 0) stopSelf(lastStart) }
        }
    }

    /** Android allows this kind of work a few hours a day; when they are used up it must stop at once. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        TransferBoard.list().forEach { TransferBoard.cancel(it.session, it.id) }
        stopSelf()
    }

    override fun onDestroy() {
        sending.shutdown()
        fetching.shutdown()
        wakeLock?.takeIf { it.isHeld }?.release()
        super.onDestroy()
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
        TransferBoard.remove(session)
        Core.disconnect(session)
    }

    // ------------------------------------------------------------- sending --

    private fun sendAll(pcId: String, pcName: String, uris: List<Uri>, batch: Batch) {
        fun trouble(name: String, detail: String) {
            val words = TransferWords.failure(name, false, detail, pcName)
            batch.troubles.add(words)
            if (!batch.watched) sayTrouble(words)
        }
        var session = 0L
        for ((i, uri) in uris.withIndex()) {
            if (batch.cancelled) break
            val file = Files.open(this, uri)
            if (file == null) {
                trouble(uri.lastPathSegment?.substringAfterLast('/') ?: "a file", "it can't be opened on the phone.")
                continue
            }
            val more = uris.size - i - 1
            if (session == 0L) try {
                session = open(pcId) { Core.connectFiles(it, pcId) }
            } catch (e: Exception) {
                Files.discard(file)
                // The files behind it would only wait just as long for nothing.
                trouble(if (more == 0) file.name else "${more + 1} files", e.message ?: "couldn't reach the PC")
                break
            }
            val done = sendOne(session, file, BoardItem(pcName, file.name, false, 0, file.size, session, 0, more, batch))
            if (done.ok) batch.sent.add(file.name)
            else if (!batch.cancelled || uris.size == 1) trouble(file.name, done.detail)
            // A broken connection carries no more files: the next one opens a new one.
            if (!done.ok && TransferWords.isLost(done.detail)) { close(session); session = 0L }
        }
        close(session)
        val words = when {
            batch.cancelled && uris.size > 1 -> TransferWords.cancelled(batch.sent.size, uris.size)
            batch.sent.isEmpty() -> null
            else -> TransferWords.sent(batch.sent, pcName)
        }
        if (words != null && !batch.watched) say(words)
        batch.over = true
        TransferBoard.tell()
    }

    /** Sends one file and waits until the PC has it, or says why not. */
    private fun sendOne(session: Long, file: Outgoing, start: BoardItem): Event.TransferDone {
        val item = start.copy(id = Core.sendFile(session, file.fd, file.name, file.size))
        TransferBoard.put(item)
        note(now = true)
        while (true) when (val ev = Core.nextEvent(session, 1000)?.let { Event.parse(it) }) {
            is Event.Transfer -> { TransferBoard.put(item.copy(done = ev.done, total = ev.total)); keepAwake(); note() }
            is Event.TransferDone -> { TransferBoard.remove(session, item.id); return ev }
            else -> {}
        }
    }

    // ------------------------------------------------------------ fetching --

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
        val saved = mutableListOf<String>()
        var where = ""
        var session = 0L
        try {
            session = open(pcId) { Core.fetchFiles(it, pcId, folder.absolutePath) }
            while (true) when (val ev = Core.nextEvent(session, 1000)?.let { Event.parse(it) }) {
                is Event.Transfer -> {
                    TransferBoard.put(BoardItem(pcName, ev.name, true, ev.done, ev.total, session, ev.id))
                    keepAwake()
                    note()
                }
                is Event.TransferDone -> {
                    val problem = if (!ev.ok) ev.detail else try {
                        where = Files.saveToDownloads(this, ev.detail, ev.name)
                        saved.add(ev.name)
                        null
                    } catch (e: Exception) { e.message ?: "Android didn't take it" }
                    if (problem != null && TransferWords.isLost(problem)) cut.add(ev.name) else cut.remove(ev.name)
                    if (problem != null && !TransferWords.isLost(problem)) sayTrouble(TransferWords.failure(ev.name, true, problem, pcName))
                    TransferBoard.remove(session, ev.id)
                }
                is Event.Closed -> return if (ev.reason.isEmpty()) Round.DONE else if (saved.isEmpty()) Round.NONE else Round.SOME
                else -> {}
            }
        } catch (e: Exception) {
            DevLog.w("files", "couldn't fetch: ${e.message}")
            return Round.NONE
        } finally {
            if (saved.isNotEmpty()) say(TransferWords.saved(saved, where))
            close(session)
            folder.deleteRecursively()
        }
    }

    // -------------------------------------------------------- shared bits --

    /** Keeps the phone from dozing off for the next ten seconds; called again as long as something moves. */
    @Synchronized private fun keepAwake() {
        val lock = wakeLock ?: getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "homeport:files")
            .apply { setReferenceCounted(false) }
            .also { wakeLock = it }
        lock.acquire(10_000)
    }

    private fun say(words: String) {
        DevLog.i("files", words)
        main.post { Toast.makeText(this, words, Toast.LENGTH_LONG).show() }
    }

    /** A file didn't go: also a notification when Homeport isn't in front. */
    private fun sayTrouble(words: String) {
        say(words)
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

    /** As from the launcher: brings back what is open instead of starting over. */
    private fun openApp(): PendingIntent = PendingIntent.getActivity(
        this, 0, packageManager.getLaunchIntentForPackage(packageName) ?: Intent(this, MainActivity::class.java),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    private var notedAt = 0L

    /** Brings the notification up to date, at most twice a second unless [now]. */
    @Synchronized private fun note(now: Boolean = false) {
        val t = SystemClock.elapsedRealtime()
        if (!now && t - notedAt < NOTE_MS) return
        notedAt = t
        getSystemService(NotificationManager::class.java).notify(PROGRESS_ID, notification())
    }

    /** The file on its way with a progress bar and Cancel. */
    private fun notification(): Notification {
        val b = NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setContentIntent(openApp())
        val item = TransferBoard.list().firstOrNull() ?: return b.setContentTitle("Homeport files").setProgress(0, 0, true).build()
        val cancel = PendingIntent.getService(
            this, 0,
            Intent(this, TransferService::class.java).setAction(ACTION_CANCEL).putExtra("session", item.session).putExtra("id", item.id),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return b.setContentTitle(item.name)
            .setContentText((if (item.incoming) "From ${item.pcName}" else "To ${item.pcName}") + if (item.more > 0) " (+${item.more})" else "")
            .setProgress(100, item.percent, item.total <= 0)
            .addAction(0, "Cancel", cancel)
            .build()
    }
}
