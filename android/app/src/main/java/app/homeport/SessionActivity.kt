package app.homeport

import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.geometry.Offset
import androidx.compose.foundation.Canvas
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.Animatable
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.graphics.Color as AColor
import android.view.animation.DecelerateInterpolator
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.border
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.HelpOutline
import androidx.compose.material.icons.automirrored.filled.VolumeOff
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import app.homeport.ui.GoodGreen
import app.homeport.ui.HomeportTheme
import app.homeport.ui.WarnAmber
import kotlin.concurrent.thread
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.platform.ViewConfiguration as ComposeViewConfiguration
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** The remote-control screen: the PC's picture, touch controls and a floating toolbar. */
private const val END_HOLD_MS = 1000
private const val LEFT_BUTTON = 272
/** The automatic keyboard opens only after no finger has touched the screen for this long. */
private const val KB_REST_MS = 700L
/** Keys that opened by themselves take no taps for this long: sliding in, and the time a person needs to notice. */
private const val KEYS_SETTLE_MS = 700L
/** Nothing from the PC for this long while live: show the "No signal" pill (a Latency event comes every second). */
private const val NO_SIGNAL_MS = 4_000L
/** A lost connection is tried again by itself for this long, then the "Try again" screen shows. */
private const val RECONNECT_MS = 120_000L
/** One reconnect try gets at most this long, so a hanging one doesn't hold up the next. */
private const val RECONNECT_TRY_MS = 8_000
/** A connect somebody asked for may take longer: the PC may be far away or slow to answer. */
private const val CONNECT_TRY_MS = 30_000
/** Waits between reconnect tries grow to at most this. */
private const val RECONNECT_WAIT_MS = 3_000L


class SessionActivity : AppCompatActivity(), Gestures.Output, KeyInput.Sink {
    private enum class Phase { Connecting, Live, Reconnecting, Ended }

    private lateinit var store: Store
    private lateinit var root: FrameLayout
    private lateinit var video: SurfaceView
    private lateinit var videoBox: FrameLayout
    private lateinit var pointer: PointerView
    private lateinit var keyInput: KeyInput
    private lateinit var gestures: Gestures
    private lateinit var overlayView: ComposeView
    private lateinit var keysView: ComposeView

    @Volatile private var session = 0L
    /** Each connection attempt gets a number; an old attempt's thread stops when it changes. */
    @Volatile private var attempt = 0
    private val attemptLock = Any()
    private var decoder: Decoder? = null
    /** All decoder calls hold this: the session thread decodes, the UI thread creates and frees. */
    private val decLock = Any()
    /** The current video format, kept so a new surface (after rotation) can be set up again. */
    private var format: Event.VideoFormat? = null
    private var videoW = 1920
    private var videoH = 1080
    private var zoom = 1f
    private val ui = Handler(Looper.getMainLooper())
    private val longPress = Runnable { gestures.onLongPress() }
    // UI state (Compose reads these directly).
    private var phase by mutableStateOf(Phase.Connecting)
    private var message by mutableStateOf("")
    private var pcName by mutableStateOf("")
    /** When the PC was last heard from (a Latency event comes every second). */
    @Volatile private var lastHeard = 0L
    /** True while the "No signal" pill shows: nothing from the PC for 4 s. */
    private var noSignal by mutableStateOf(false)
    /** The session thread's view of the pill, so it posts only changes. */
    @Volatile private var noSignalShown = false
    /** What the decoder feeds and when to ask for a full picture (see FrameGate). */
    private val frameGate = FrameGate()
    /** The reconnect loop's generation: a new connect or leaving the screen cancels it. */
    @Volatile private var reconnectGen = 0
    private var rtt by mutableStateOf<Int?>(null)
    private var panelOpen by mutableStateOf(false)
    private var handleYFraction by mutableFloatStateOf(0.5f)
    private var keysVisible by mutableStateOf(false)
    private var portrait by mutableStateOf(false)
    /** The last about 40 characters sent from the phone's keyboard; never logged or saved. */
    private var typedText by mutableStateOf("")
    /** The session toggle for the automatic keyboard; the same value as the Settings switch. */
    private var autoKb by mutableStateOf(true)
    /** True while the open keyboard was opened by a TextFocus event (so only then may it close by itself). */
    private var kbAuto = false
    /** What the PC last said: a text box there has keyboard focus. */
    private var pcTextFocus = false
    /** False until the PC's first TextFocus of this connection (its state at connect) has arrived. */
    private var textFocusSeen = false
    private val typedClear = Runnable { typedText = "" }
    /** Whether the PC's clipboard works right now. Copy and paste stay off until it comes back. */
    private var clipOff = false
    /** True while waiting for the PC's text to confirm a Copy press (see copyClipboard). */
    private var copyWaiting = false
    /** The Copy press got no text from the PC in 1.5 s: say so. A new press re-arms this. */
    private val copyTimeout = Runnable {
        copyWaiting = false
        toast("Nothing new was copied. Select something on the PC first.")
    }
    // The automatic keyboard waits for a quiet thumb (0.14): see askKeyboard().
    private var fingerDown = false
    private var lastTouchEnd = 0L
    private var kbAsked = false
    private val kbOpen = Runnable { openAskedKeyboard() }
    private var imeBottom = 0
    private var imeInset = 0
    private var imeFrame = 0
    private var imeSeen = false
    private var touchMode by mutableStateOf(false)
    private var showQuality by mutableStateOf(false)
    /** The PC's own actions (id to label), asked for when the controls open; empty for older PCs. */
    private data class PcAct(val id: String, val label: String, val state: Boolean?)
    private var pcActions by mutableStateOf<List<PcAct>>(emptyList())
    private var actionRunning by mutableStateOf<String?>(null)
    private var actionsAsked = false
    /** Shortcuts the PC offers (by number, see Core.SHORTCUTS); PCs before 0.6 offer none. */
    private var shortcuts by mutableStateOf<List<Int>>(emptyList())
    private var shortcutMenu by mutableStateOf(false)
    /** The PC's screens when it has more than one, and which one is showing. */
    private var screens by mutableStateOf<List<Event.ScreenInfo>>(emptyList())
    private var currentScreen by mutableIntStateOf(0)
    private var screenMenu by mutableStateOf(false)
    /** Plays the PC's sound (UI thread only). */
    private var audio: AudioPlayer? = null
    /** Sends the phone's microphone to the PC when switched on (off by default). */
    private var canMic by mutableStateOf(false)
    private var micOn by mutableStateOf(false)
    private var mic: MicRecorder? = null
    private var askingMicPermission = false
    private var autoMicTried = false
    private var showHelp by mutableStateOf(false)
    private var ctrl by mutableStateOf(false)
    private var alt by mutableStateOf(false)
    private var meta by mutableStateOf(false)
    /** Files on their way, by transfer id (over the session; older PCs). */
    private val transfers = mutableStateMapOf<Int, Event.Transfer>()
    /** Files on their way over the service's own connections (TransferBoard). */
    private var boardItems by mutableStateOf<List<BoardItem>>(emptyList())
    private var boardWaiting by mutableIntStateOf(0)
    private val boardWatch: () -> Unit = { ui.post { boardItems = TransferBoard.list(); boardWaiting = TransferBoard.waiting } }
    /** The file picker is open: leaving for it must not end the session. */
    private var picking = false
    /** The person went to the file picker: coming back with no session reconnects by itself. */
    private var leftForPicker = false
    /** The PC can open its file picker for us (Get File); PCs before 0.21 do not. */
    private var pcPicksFiles by mutableStateOf(false)
    private val clipboard by lazy { getSystemService(ClipboardManager::class.java) }

    private val askMic = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        askingMicPermission = false
        if (granted) startMic() else toast("Microphone permission was not given.")
    }

    /** Android 13+ asks once whether files may show a notification; whatever the answer, sending goes on. */
    private val askNotify = registerForActivityResult(ActivityResultContracts.RequestPermission()) { pick() }

    private val pickFiles = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        picking = false
        val id = intent.getStringExtra("id") ?: return@registerForActivityResult
        // The files go to the service: they finish even when the session ended meanwhile.
        TransferService.send(applicationContext, id, pcName, uris)
    }

    /** Send File: the notification permission first (once), then the picker. */
    private fun sendFiles() {
        if (android.os.Build.VERSION.SDK_INT >= 33 &&
            androidx.core.content.ContextCompat.checkSelfPermission(this, android.Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            picking = true
            askNotify.launch(android.Manifest.permission.POST_NOTIFICATIONS)
            return
        }
        pick()
    }

    private fun pick() {
        picking = true
        leftForPicker = true
        pickFiles.launch(arrayOf("*/*"))
    }

    /** Get File: the PC opens its picker and sends what is chosen here (PCs from 0.21 on). */
    private fun getFiles() {
        val s = session
        if (s == 0L || phase != Phase.Live) {
            toast("Connect to the PC first.")
            return
        }
        DevLog.i("panel", "Get File")
        Core.pickFiles(s)
        toast("Choose a file on the PC's screen.")
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        DevLog.init(this)
        store = Store(this)
        // One listener for the whole process: network changes reach the core.
        Core.watchNetwork(this)
        // Settings changed elsewhere (the home screen's Settings) apply to a live session at once.
        prefWatch = android.content.SharedPreferences.OnSharedPreferenceChangeListener { _, k ->
            if (k == "scrollSpeed" || k == "scrollInverted" || k == "pointerSpeed") updateSpeed()
            if (k == "fixedCursor") applyCamera()
        }.also { store.prefs.registerOnSharedPreferenceChangeListener(it) }
        handleYFraction = store.handleYFraction
        pcName = intent.getStringExtra("name") ?: "your PC"
        touchMode = store.touchMode
        autoKb = store.autoKeyboard
        showHelp = !store.gestureHelpSeen
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        // The window is told about the keyboard's height (it is not moved: the keys bar and picture do that).
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }

        portrait = resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_PORTRAIT
        gestures = Gestures(this, this).apply { touchMode = this@SessionActivity.touchMode }
        root = FrameLayout(this).apply { setBackgroundColor(AColor.BLACK) }
        video = SurfaceView(this)
        pointer = PointerView(this)
        // The picture and the pointer live in a box that clips: whatever zoom and pan do, nothing
        // is drawn outside the picture's area. The box starts at the screen's top-left corner, so
        // positions inside it are the same as positions in the screen.
        videoBox = FrameLayout(this).apply { clipChildren = true; clipToPadding = true }
        videoBox.addView(video, FrameLayout.LayoutParams(-1, -1, Gravity.CENTER))
        videoBox.addView(pointer, FrameLayout.LayoutParams(-1, -1))
        root.addView(videoBox, FrameLayout.LayoutParams(-1, -1, Gravity.TOP))
        keyInput = KeyInput(this, this)
        root.addView(keyInput, FrameLayout.LayoutParams(1, 1))
        // Every touch, anywhere on the screen, works the pointer, upright and sideways.
        root.setOnTouchListener { _, e -> gestures.onTouch(e) }
        onBackPressedDispatcher.addCallback(this, object : androidx.activity.OnBackPressedCallback(true) {
            override fun handleOnBackPressed() = back()
        })

        root.addView(ComposeView(this).apply { setContent { HomeportTheme { EdgeHandleAndPanel() } } },
            FrameLayout.LayoutParams(-1, -1))
        keysView = ComposeView(this).apply { visibility = View.GONE; setContent { HomeportTheme { KeysBar() } } }
        root.addView(keysView, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM))
        // Full-screen layer for connecting, errors, help and quality; hidden when not needed.
        overlayView = ComposeView(this).apply { setContent { HomeportTheme { Overlay() } } }
        root.addView(overlayView, FrameLayout.LayoutParams(-1, -1))
        setContentView(root)

        // Keys bar sits just above the phone keyboard when it is open.
        root.setOnApplyWindowInsetsListener { _, insets ->
            imeInset = WindowInsetsCompat.toWindowInsetsCompat(insets).getInsets(WindowInsetsCompat.Type.ime()).bottom
            updateIme()
            insets
        }
        // Older Androids don't pass the keyboard on as an inset; the visible part of the window shows it.
        root.viewTreeObserver.addOnGlobalLayoutListener {
            val r = android.graphics.Rect()
            root.getWindowVisibleDisplayFrame(r)
            val below = (root.rootView.height - r.bottom).coerceAtLeast(0)
            imeFrame = if (below > 120 * resources.displayMetrics.density) below else 0
            updateIme()
        }
        keysView.addOnLayoutChangeListener { _, _, t, _, b, _, ot, _, ob -> noteKeysTop(); if (b - t != ob - ot) retarget() }
        video.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(h: SurfaceHolder) {
                synchronized(decLock) {
                    decoder?.release()
                    decoder = Decoder(h.surface)
                }
                // A new surface needs the decoder set up again and a full picture. Only with a
                // session: bringing the picture back after the session ended is a dead black screen.
                if (session == 0L) return
                format?.let {
                    applyFormat(it)
                    Core.requestKeyframe(session)
                }
            }
            override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, hh: Int) {}
            override fun surfaceDestroyed(h: SurfaceHolder) {
                synchronized(decLock) { decoder?.release(); decoder = null }
            }
        })
        root.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> fitVideo() }
        registerDebugZoom()
        updateLayers()
        connect()
    }

    override fun onConfigurationChanged(newConfig: android.content.res.Configuration) {
        super.onConfigurationChanged(newConfig)
        val p = newConfig.orientation == android.content.res.Configuration.ORIENTATION_PORTRAIT
        if (p == portrait) return
        DevLog.i("session", "rotated portrait=$p")
        portrait = p
        // The picture is laid out again for the new shape. Each way up has its own view: filled
        // upright (set once the screen has its new size), the whole picture sideways.
        camAnim?.cancel(); camAnim = null
        typing = false; savedCam = null
        resetZoom()
        fillDue = p
        // With the keyboard open, closing it later gives the new way's own view, not the old one.
        if (keysVisible) root.post { enterTyping(rotated = true) }
        fitVideo()
    }

    /** The keys bar rides on top of the phone keyboard; the picture re-aims to what is left above it. */
    private fun updateIme() {
        val ime = max(imeInset, imeFrame)
        if (ime == imeBottom) return
        imeBottom = ime
        (keysView.layoutParams as FrameLayout.LayoutParams).bottomMargin = ime
        keysView.requestLayout()
        if (ime > 0) imeSeen = true
        // The phone keyboard was closed by its own button: close the keys bar too.
        if (ime == 0 && imeSeen && keysVisible) root.post { setKeyboard(false) } else retarget()
    }

    /** From when (uptime ms) the keys take taps: right after they opened by themselves, a tap was meant for what was there before. */
    private var keysFrom = 0L

    /** Where the keys bar begins, for what has to stay above it (the handle and the controls); no limit while it is closed. */
    private var keysTopPx by mutableFloatStateOf(Float.MAX_VALUE)
    private fun noteKeysTop() {
        keysTopPx = if (keysView.visibility == View.VISIBLE && keysView.height > 0) (root.height - imeBottom - keysView.height).toFloat() else Float.MAX_VALUE
    }

    /** Opens or closes the phone keyboard and keys bar; the picture pans to the cursor while typing. */
    private fun setKeyboard(on: Boolean, auto: Boolean = false) {
        if (on == keysVisible && on == typing) return
        kbAuto = on && auto
        keysFrom = if (kbAuto) SystemClock.uptimeMillis() + KEYS_SETTLE_MS else 0L
        keysVisible = on
        DevLog.i("panel", "Keyboard visible=$on")
        if (on) {
            panelOpen = false
            imeSeen = false
            keyInput.show()
            enterTyping()
        } else {
            keyInput.hide()
            exitTyping()
            ui.removeCallbacks(typedClear)
            typedText = ""
        }
        updateLayers()
    }

    /** The PC says a text box has (or lost) focus: open the keyboard, or close one that opened by itself. */
    private fun textFocus(active: Boolean) {
        val first = !textFocusSeen
        textFocusSeen = true
        pcTextFocus = active
        // A box that already had focus when we connected doesn't pop the keyboard over the picture:
        // it opens on the next tap instead (see button()).
        if (active && !first && autoKb && !keysVisible) askKeyboard()
        if (!active && keysVisible && kbAuto) setKeyboard(false)
        DevLog.i("textfocus", "PC text focus active=$active (first=$first, autoKb=$autoKb, keysVisible=$keysVisible)")
    }

    /** Shows the full-screen layer only when it has something to show, so it never blocks touches. */
    private fun updateLayers() {
        val needOverlay = phase != Phase.Live || showQuality || showHelp
        overlayView.visibility = if (needOverlay) View.VISIBLE else View.GONE
        keysView.visibility = if (keysVisible && phase == Phase.Live) View.VISIBLE else View.GONE
        noteKeysTop()
    }


    // ------------------------------------------------------------- network --

    /** Counted on the reconnect thread too, so no number may be given out twice: an old attempt would go on. */
    private fun nextAttempt() = synchronized(attemptLock) { ++attempt }

    private fun connect() {
        val id = intent.getStringExtra("id") ?: return finish()
        val my = nextAttempt()
        reconnectGen++ // a manual connect cancels any reconnect loop
        // A new connection may be to a PC that draws its own pointer.
        pointer.clear()
        pcCursorKnown = false
        textFocusSeen = false; pcTextFocus = false
        // The new PC reports its clipboard state right after it connects.
        clipOff = false; copyWaiting = false
        ui.removeCallbacks(copyTimeout)
        cancelKeyboardAsk(null)
        stopMic(notifyPc = false)
        canMic = false
        autoMicTried = false
        shortcuts = emptyList()
        screens = emptyList()
        // A new session starts clean: no lost-frame wait, no "No signal" pill.
        frameGate.reset()
        noSignal = false
        noSignalShown = false
        lastHeard = SystemClock.elapsedRealtime()
        // While reconnecting, the "Connection lost" screen stays up; the first
        // try happens right away and the phase only changes on success or when
        // the tries run out.
        if (phase != Phase.Reconnecting) {
            phase = Phase.Connecting
            DevLog.i("session", "phase=Connecting attempt=$my pc=$pcName")
            message = "Connecting to $pcName…"
            updateLayers()
        }
        thread(name = "homeport-session") {
            val s = try {
                openSession(id, my, CONNECT_TRY_MS)
            } catch (e: Exception) {
                DevLog.w("session", "connect failed: ${e.message}")
                runOnUiThread { if (attempt == my) end(e.message ?: "Couldn't reach the PC.") }
                return@thread
            }
            if (attempt != my) { Core.disconnect(s); return@thread }
            session = s
            DevLog.i("session", "connected (core session open)")
            when (val ended = eventLoop(s, my, id)) {
                is LoopEnd.Closed -> runOnUiThread { if (attempt == my) onClosed(ended.reason, ended.lost) }
                LoopEnd.Stale -> {}
            }
        }
    }

    /** Why a session's event loop ended. */
    private sealed class LoopEnd {
        /** The screen was left, or a newer attempt took over. */
        object Stale : LoopEnd()
        /** The session ended; `lost` says the connection itself broke. */
        data class Closed(val reason: String, val lost: Boolean) : LoopEnd()
    }

    /** Opens the session to the PC: seeds its known addresses, connects, and
     * remembers where it is so the next connect skips the lookup. Throws when
     * the PC could not be reached. */
    @Throws(Exception::class)
    private fun openSession(id: String, my: Int, withinMs: Int): Long {
        val client = Core.client(store)
        // Go straight to the PC's last known address; the lookup only fills gaps.
        val known = store.pcs().firstOrNull { it.id == id }?.addrs.orEmpty()
        if (known.isNotEmpty()) runCatching { Core.seedAddrs(client, id, known) }
        val dm = resources.displayMetrics
        val maxW = max(dm.widthPixels, dm.heightPixels)
        val maxH = min(dm.widthPixels, dm.heightPixels)
        val s = Core.connect(
            client, id, deviceName(this@SessionActivity), maxW, maxH, store.kbps, store.fps,
            Decoder.hasHardwareHevc(), cacheDir.absolutePath, store.mutePc, withinMs,
        )
        if (attempt != my) {
            Core.disconnect(s)
            throw IllegalStateException("a newer attempt took over")
        }
        // Remember where the PC is now, so the next connect skips the lookup.
        val addrs = runCatching { Core.remoteAddrs(client, id) }.getOrDefault("")
        if (addrs.isNotEmpty()) store.setAddrs(id, addrs)
        return s
    }

    /** After a lost connection: try again by itself for two minutes. One try
     * gets at most [RECONNECT_TRY_MS], waits between tries grow to
     * [RECONNECT_WAIT_MS], and when the tries run out the "Try again" screen
     * shows as before. Leaving the screen or connecting again cancels the loop
     * through the generation counter. */
    private fun reconnect(reason: String) {
        val gen = ++reconnectGen
        val id = intent.getStringExtra("id") ?: return
        thread(name = "homeport-reconnect") {
            val deadline = SystemClock.elapsedRealtime() + RECONNECT_MS
            var waitMs = 0L
            while (reconnectGen == gen && SystemClock.elapsedRealtime() < deadline) {
                if (waitMs > 0) {
                    val left = deadline - SystemClock.elapsedRealtime()
                    if (left <= 0) break
                    Thread.sleep(minOf(waitMs, left))
                }
                val my = nextAttempt()
                val s = runCatching { openSession(id, my, RECONNECT_TRY_MS) }.getOrDefault(0L)
                if (s == 0L) {
                    waitMs = if (waitMs == 0L) 500L else minOf(waitMs * 2, RECONNECT_WAIT_MS)
                    continue
                }
                if (reconnectGen != gen || attempt != my) { Core.disconnect(s); break }
                session = s
                DevLog.i("session", "reconnected (core session open)")
                // Set by the event loop when the first picture lands, so the
                // decision below does not race the phase change on the UI thread.
                var wentLive = false
                when (val ended = eventLoop(s, my, id) { wentLive = true }) {
                    is LoopEnd.Closed -> {
                        if (!ended.lost) {
                            // The PC ended it, or it is not paired: stop, show the end screen.
                            runOnUiThread { if (attempt == my) end(ended.reason) }
                            return@thread
                        }
                        if (wentLive) {
                            // It went live and is now lost: hand it to a fresh reconnect window.
                            runOnUiThread { if (attempt == my) onClosed(ended.reason, true) }
                            return@thread
                        }
                        // It dropped before any picture: count it as a failed try and go on.
                        runOnUiThread { if (reconnectGen == gen) clearSession() }
                        waitMs = 500L
                    }
                    LoopEnd.Stale -> return@thread
                }
            }
            // Out of tries (or stopped): the "Try again" screen, as before.
            runOnUiThread {
                if (reconnectGen == gen && phase == Phase.Reconnecting) {
                    end(reason)
                }
            }
        }
    }

    /** The session ended. When the connection itself broke while the session
     * was live, keep the last picture and try again by itself; otherwise show
     * the end screen as before. */
    private fun onClosed(reason: String, lost: Boolean) {
        if (lost && phase == Phase.Live) lostConnection(reason) else end(reason)
    }

    /** The connection broke while the session was live: keep the last picture
     * (darkened), say so, and try again by itself for two minutes. */
    private fun lostConnection(reason: String) {
        DevLog.i("session", "phase=Reconnecting reason=$reason")
        clearSession()
        exitTyping()   // the view from before the keyboard is the one to come back to
        // What the PC says about itself right after connecting counts as news again. Above all a
        // text box that had focus all along must not open the keyboard.
        textFocusSeen = false; pcTextFocus = false
        clipOff = false; copyWaiting = false
        ui.removeCallbacks(copyTimeout)
        cancelKeyboardAsk(null)
        frameGate.reset()
        noSignal = false
        noSignalShown = false
        phase = Phase.Reconnecting
        message = "Connection lost. Reconnecting to $pcName…"
        updateLayers()
        reconnect(reason)
    }

    /** Reads the session's events until it ends or a newer attempt takes over,
     * and says which of the two happened. [onLive] fires, on this thread, when
     * the first picture of the session lands. */
    private fun eventLoop(s: Long, my: Int, id: String, onLive: () -> Unit = {}): LoopEnd {
        while (attempt == my) {
            val bytes = Core.nextEvent(s, 50)
            if (bytes == null) {
                synchronized(decLock) { decoder?.drain() }
                // Nothing from the PC for 4 s while live: say so. The next sign
                // of life takes the pill away by itself.
                val silent = phase == Phase.Live && SystemClock.elapsedRealtime() - lastHeard > NO_SIGNAL_MS
                if (silent != noSignalShown) {
                    noSignalShown = silent
                    runOnUiThread { noSignal = silent }
                }
                continue
            }
            lastHeard = SystemClock.elapsedRealtime()
            when (val ev = Event.parse(bytes)) {
                is Event.Frame -> {
                    // A frame the decoder had no room for is lost, and every
                    // frame after it is broken until the next full picture:
                    // skip those, keep the last good picture on screen, and ask
                    // the PC for a full one, at most once every 2 s.
                    if (frameGate.accept(ev.keyframe)) {
                        // Without a decoder (no surface yet) nothing is lost: a new one gets a full picture anyway.
                        val fed = synchronized(decLock) {
                            decoder?.decode(ev.data, ev.offset, ev.ptsUs, ev.keyframe) ?: true
                        }
                        if (!fed && frameGate.lost()) DevLog.w("decoder", "a frame was lost: waiting for the next full picture")
                    }
                    val now = SystemClock.elapsedRealtime()
                    if (frameGate.askDue(now)) {
                        frameGate.asked(now)
                        Core.requestKeyframe(s)
                    }
                }
                is Event.VideoFormat -> { onLive(); runOnUiThread { applyFormat(ev) } }
                is Event.Connected -> runOnUiThread { DevLog.i("session", "host says hello: ${ev.hostName}"); pcName = ev.hostName; message = "Waiting for the picture…" }
                is Event.TextFocus -> runOnUiThread { if (attempt == my) textFocus(ev.active) }
                is Event.Latency -> runOnUiThread { rtt = ev.rttMs }
                is Event.Notice -> runOnUiThread {
                    DevLog.i("session", "notice: ${ev.text}")
                    message = ev.text
                    // It explains why nothing came (too long to copy, say), so don't add "nothing copied".
                    if (copyWaiting) { copyWaiting = false; ui.removeCallbacks(copyTimeout) }
                    // A running session has no overlay, so the notice is a short message.
                    if (phase == Phase.Live) toast(ev.text)
                }
                is Event.Clipboard -> runOnUiThread { clipboardFromPc(ev.text) }
                is Event.ClipboardState -> runOnUiThread { clipboardState(ev.on) }
                is Event.Transfer -> runOnUiThread { transfers[ev.id] = ev }
                is Event.TransferDone -> runOnUiThread { transferDone(ev) }
                // The PC has files for this phone: the service fetches them on a connection of its
                // own, so they arrive even after the session ends. Android can refuse the start while
                // the app is in the background; the files wait on the PC, which tells the next session.
                is Event.FilesWaiting -> runCatching { TransferService.fetch(applicationContext, id, pcName) }
                    .onFailure { DevLog.w("files", "could not start the fetch: ${it.message}") }
                is Event.Cursor -> runOnUiThread { if (attempt == my) pcCursor(ev) }
                is Event.CursorShape -> {
                    val b = Bitmap.createBitmap(ev.argb, ev.width, ev.height, Bitmap.Config.ARGB_8888)
                    runOnUiThread {
                        if (attempt != my) { b.recycle(); return@runOnUiThread }
                        pointerScreenW = ev.screenWidth
                        pointer.setShape(b, ev.hotX, ev.hotY)
                        placePointer()
                    }
                }
                is Event.AudioStart -> runOnUiThread {
                    if (attempt == my && session == s) {
                        stopAudio()
                        audio = AudioPlayer(s, ev.sampleRate, ev.channels).also { it.start() }
                    }
                }
                is Event.WakeInfo -> store.setMacs(id, ev.macs)
                is Event.Features -> runOnUiThread {
                    if (attempt == my) {
                        shortcuts = ev.shortcuts.filter { it in Core.SHORTCUTS.indices }.distinct()
                        canMic = (ev.bits and Core.FEATURE_MIC) != 0
                        pcPicksFiles = (ev.bits and Core.FEATURE_PICK_FILES) != 0
                        maybeAutoStartMic()
                    }
                }
                is Event.Screens -> runOnUiThread {
                    if (attempt == my) { screens = ev.screens; currentScreen = ev.current }
                }
                is Event.Closed -> return LoopEnd.Closed(ev.reason, ev.lost)
                null -> {}
            }
        }
        return LoopEnd.Stale
    }

    /** Stops the sound; its thread is gone when this returns, so the session can be closed. */
    private fun stopAudio() {
        audio?.stop()
        audio = null
    }

    private fun startMic() {
        val s = session
        if (s == 0L || phase != Phase.Live || !canMic) return
        stopMic(notifyPc = false)
        micOn = true
        mic = MicRecorder(s) { err ->
            runOnUiThread {
                micOn = false
                mic = null
                if (err != null) toast(err)
            }
        }.also { it.start() }
    }

    private fun stopMic(notifyPc: Boolean = true) {
        val m = mic
        mic = null
        micOn = false
        m?.stop(notifyPc)
    }

    private fun toggleMic() {
        if (micOn) {
            DevLog.i("panel", "microphone=false")
            stopMic()
            return
        }
        if (!canMic) {
            toast("Update Homeport on the PC to use the phone's microphone.")
            return
        }
        if (androidx.core.content.ContextCompat.checkSelfPermission(this, android.Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        ) {
            DevLog.i("panel", "microphone=true")
            startMic()
        } else {
            askingMicPermission = true
            askMic.launch(android.Manifest.permission.RECORD_AUDIO)
        }
    }

    /** Starts the phone microphone once per connection when "Turn microphone on automatically" is on. */
    private fun maybeAutoStartMic() {
        if (autoMicTried || !store.autoMic || !canMic || micOn || phase != Phase.Live || session == 0L || showHelp) return
        autoMicTried = true
        if (androidx.core.content.ContextCompat.checkSelfPermission(this, android.Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        ) {
            DevLog.i("panel", "microphone=true (auto)")
            startMic()
        } else {
            askingMicPermission = true
            askMic.launch(android.Manifest.permission.RECORD_AUDIO)
        }
    }

    /** Stops the mic, sound and the session's own state. The picture and the
     * surface stay, so a reconnect keeps showing the last frame. Half-typed
     * Ctrl/Alt are let go: the session that follows starts without them. */
    private fun clearSession() {
        stopMic(notifyPc = false)
        ctrl = false; alt = false; meta = false
        keyInput.hide()
        val s = session
        session = 0
        stopAudio()
        if (s != 0L) thread { Core.disconnect(s) }
        ui.removeCallbacks(typedClear); typedText = ""
        transfers.clear()
        autoMicTried = false
    }

    private fun end(reason: String) {
        DevLog.i("session", "phase=Ended reason=$reason")
        clearSession()
        camAnim?.cancel(); typing = false; savedCam = null
        phase = Phase.Ended
        placePointer()
        message = reason
        updateLayers()
    }

    private fun applyFormat(f: Event.VideoFormat) {
        format = f
        videoW = f.width; videoH = f.height
        // A session going live upright starts filled, before the first picture is shown.
        // A reconnect is not a new session: it keeps the view and zoom the user had.
        if (phase != Phase.Live && phase != Phase.Reconnecting && portrait) { resetZoom(); fillDue = true }
        fitVideo()
        synchronized(decLock) {
            val d = decoder ?: return
            try {
                d.configure(f.hevc, f.width, f.height, f.fps)
            } catch (e: Exception) {
                DevLog.e("decoder", "all decoders failed for ${f.width}x${f.height} hevc=${f.hevc}", e)
                end("Couldn't start video playback on this device.")
                return
            }
        }
        DevLog.i("session", "video format ${f.width}x${f.height} fps=${f.fps} hevc=${f.hevc}")
        if (phase != Phase.Live) {
            phase = Phase.Live
            DevLog.i("session", "phase=Live")
            updateLayers()
            placePointer()
            clipboardToPc()
        }
        maybeAutoStartMic()
        updateSpeed()
    }

    override fun onResume() {
        super.onResume()
        TransferBoard.appInFront = true
        TransferBoard.observe(boardWatch)
        boardWatch()
        // Back from the file picker with no session (it ended while the picker was up):
        // connect again by itself, so the person does not have to.
        if (leftForPicker) {
            leftForPicker = false
            if (phase == Phase.Ended && !isFinishing && !isDestroyed) {
                DevLog.i("session", "back from the picker without a session: connecting again")
                connect()
            }
        }
    }

    override fun onPause() {
        TransferBoard.appInFront = false
        TransferBoard.stopObserving(boardWatch)
        super.onPause()
    }

    override fun onStop() {
        super.onStop()
        // Leaving the app ends the session, so the PC is never left open
        // (except for the file picker or the microphone permission prompt, which come straight back).
        // Files on their way do not stop: the service carries them on its own connections.
        if (!isChangingConfigurations && !picking && !askingMicPermission) finish()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) clipboardToPc()
    }

    // ---------------------------------------------------- clipboard, files --

    private fun clipboardFromPc(text: String) {
        // The Copy button is waiting for exactly this: text from the PC means the copy worked.
        if (copyWaiting) {
            copyWaiting = false
            ui.removeCallbacks(copyTimeout)
            toast("Copied to the phone")
        }
        clipboard.setPrimaryClip(ClipData.newPlainText("Copied on $pcName", text))
        store.clipSyncedAt = clipboard.primaryClipDescription?.timestamp ?: System.currentTimeMillis()
    }

    /** The PC says whether its clipboard works. Off when it first says so: tell the owner once. */
    private fun clipboardState(on: Boolean) {
        val wasOff = clipOff
        clipOff = !on
        DevLog.i("clipboard", "PC clipboard state on=$on wasOff=$wasOff")
        if (!on && !wasOff) toast("The PC's clipboard isn't running, so copy and paste don't work right now.")
    }

    /** Sends text copied on the phone since the last exchange. Android only allows this while Homeport is in front. */
    private fun clipboardToPc() {
        if (session == 0L || phase != Phase.Live) return
        val desc = clipboard.primaryClipDescription ?: return
        val synced = store.clipSyncedAt
        if (desc.timestamp <= synced) return
        store.clipSyncedAt = desc.timestamp
        // The very first time, don't push whatever old text happens to be there.
        if (synced == 0L) return
        val text = clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString()
        if (text.isNullOrBlank()) return
        // Too long: say so once (the timestamp is already marked) and don't send it.
        if (text.toByteArray().size > Core.MAX_CLIPBOARD) {
            toast("That text is too long to copy (the limit is about 60,000 letters).")
            return
        }
        Core.clipboard(session, text)
    }

    /**
     * Puts the text copied on the phone on the PC's clipboard and pastes it where the PC's
     * cursor is (Shift+Insert). The PC handles messages in order, so its clipboard is set first.
     */
    private fun pasteClipboard() {
        if (session == 0L) return
        if (clipOff) {
            toast("The PC's clipboard isn't running, so copy and paste don't work right now.")
            return
        }
        val text = clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString()
        if (text.isNullOrEmpty()) { toast("Nothing is copied on the phone."); return }
        if (text.toByteArray().size > Core.MAX_CLIPBOARD) {
            toast("That text is too long to copy (the limit is about 60,000 letters).")
            return
        }
        clipboard.primaryClipDescription?.timestamp?.let { store.clipSyncedAt = it }
        Core.clipboard(session, text)
        tapMods(listOf(Keys.LEFTSHIFT), Keys.INSERT)
    }

    /**
     * Copies on the PC with Ctrl+Insert (never Ctrl+C, which stops a running program). Then waits
     * up to 1.5 s for the PC's text: it means the copy worked. A second press starts over.
     */
    private fun copyClipboard() {
        if (session == 0L) return
        if (clipOff) {
            toast("The PC's clipboard isn't running, so copy and paste don't work right now.")
            return
        }
        tapMods(listOf(Keys.LEFTCTRL), Keys.INSERT)
        copyWaiting = true
        ui.removeCallbacks(copyTimeout)
        ui.postDelayed(copyTimeout, 1500)
    }

    /** One file over the session finished (PCs before 0.21 still send this way). */
    private fun transferDone(ev: Event.TransferDone) {
        transfers.remove(ev.id)
        val app = applicationContext
        when {
            // The same words the service uses, so a cancel or a full phone reads the same either way.
            !ev.ok -> toast(TransferWords.failure(ev.name, ev.incoming, ev.detail, pcName))
            ev.incoming -> thread {
                val r = runCatching { Files.saveToDownloads(app, ev.detail, ev.name) }
                runOnUiThread {
                    toast(r.fold({ TransferWords.saved(ev.name, it) }, { "Couldn't save ${ev.name}: ${it.message}" }))
                }
            }
            else -> toast(TransferWords.sent(ev.name, pcName))
        }
    }

    private fun toast(text: String) = Toast.makeText(applicationContext, text, Toast.LENGTH_LONG).show()

    /**
     * Debug builds only: `am broadcast -a app.homeport.DEBUG_ZOOM --ef f 3 --ef x 540 --ef y 1170
     * --ef px 0 --ef py 0` calls the same zoom function a pinch calls (factor, focus, pan), so
     * zoom and pan can be tested without two fingers. `am broadcast -a app.homeport.DEBUG_VIEW`
     * changes nothing and writes where the view is, for the checks.
     */
    private var debugReceiver: android.content.BroadcastReceiver? = null
    private var prefWatch: android.content.SharedPreferences.OnSharedPreferenceChangeListener? = null
    private fun registerDebugZoom() {
        if (applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE == 0) return
        val r = object : android.content.BroadcastReceiver() {
            override fun onReceive(c: android.content.Context, i: Intent) {
                if (i.action == "app.homeport.DEBUG_VIEW") { logDebugView(); return }
                if (i.action == "app.homeport.DEBUG_TWO_SLIDE") { debugTwoFingerSlide(i.getFloatExtra("dy", -240f)); return }
                if (i.action == "app.homeport.DEBUG_KEY") { tap(i.getIntExtra("code", 109)); return }
                if (i.action == "app.homeport.DEBUG_SCROLL") { store.scrollSpeed = i.getFloatExtra("v", 1f); return }
                val f = i.getFloatExtra("f", 1f)
                val x = i.getFloatExtra("x", root.width / 2f); val y = i.getFloatExtra("y", root.height / 2f)
                zoom(f, x, y, i.getFloatExtra("px", 0f), i.getFloatExtra("py", 0f))
                DevLog.i("session", "debug zoom now=$zoom tx=${video.translationX} ty=${video.translationY}")
            }
        }
        debugReceiver = r
        val filter = android.content.IntentFilter("app.homeport.DEBUG_ZOOM").apply {
            addAction("app.homeport.DEBUG_VIEW")
            addAction("app.homeport.DEBUG_TWO_SLIDE")
            addAction("app.homeport.DEBUG_KEY")
            addAction("app.homeport.DEBUG_SCROLL")
        }
        // Debug builds only; exported so adb can send it (Android 14+ requires saying so, or it crashes).
        androidx.core.content.ContextCompat.registerReceiver(this, r, filter, androidx.core.content.ContextCompat.RECEIVER_EXPORTED)
    }

    /** Debug builds only: feeds a real two-finger vertical slide into Gestures so break-test checks scrolling while zoomed. */
    private fun debugTwoFingerSlide(totalDy: Float) {
        val cx = (root.width.takeIf { it > 0 } ?: 1080) / 2f
        val y0 = (root.height.takeIf { it > 0 } ?: 2340) * 0.6f
        val t0 = SystemClock.uptimeMillis()
        val p0 = MotionEvent.PointerProperties().apply { id = 0; toolType = MotionEvent.TOOL_TYPE_FINGER }
        val p1 = MotionEvent.PointerProperties().apply { id = 1; toolType = MotionEvent.TOOL_TYPE_FINGER }
        val props = arrayOf(p0, p1)
        fun coords(x: Float, y: Float) = MotionEvent.PointerCoords().apply { this.x = x; this.y = y; pressure = 1f; size = 1f }
        fun send(dt: Long, action: Int, count: Int, y: Float) {
            val cs = if (count == 1) arrayOf(coords(cx - 60f, y)) else arrayOf(coords(cx - 60f, y), coords(cx + 60f, y))
            val ps = if (count == 1) arrayOf(p0) else props
            val ev = MotionEvent.obtain(t0, t0 + dt, action, count, ps, cs, 0, 0, 1f, 1f, 0, 0, 0, 0)
            gestures.onTouch(ev)
            ev.recycle()
        }
        send(0L, MotionEvent.ACTION_DOWN, 1, y0)
        send(10L, MotionEvent.ACTION_POINTER_DOWN or (1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT), 2, y0)
        for (step in 1..8) {
            send(10L + step * 12L, MotionEvent.ACTION_MOVE, 2, y0 + totalDy * (step / 8f))
        }
        val yEnd = y0 + totalDy
        send(115L, MotionEvent.ACTION_POINTER_UP or (1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT), 2, yEnd)
        send(125L, MotionEvent.ACTION_UP, 1, yEnd)
    }

    private fun logDebugView() {
        val bottom = picT + video.translationY + zoom * picH
        DevLog.i("session", "view zoom=${two(zoom)} tx=${video.translationX.roundToInt()} ty=${video.translationY.roundToInt()} " +
            "area=${areaW().toInt()}x${areaH().toInt()} fill=${two(fillZoom)} following=$following typing=$typing bottom=${bottom.roundToInt()}")
    }

    /** Two decimals with a point, whatever the phone's language. */
    private fun two(v: Float) = String.format(java.util.Locale.ROOT, "%.2f", v)

    override fun onDestroy() {
        debugReceiver?.let { unregisterReceiver(it) }
        prefWatch?.let { store.prefs.unregisterOnSharedPreferenceChangeListener(it) }
        nextAttempt()
        reconnectGen++ // leaving the screen stops any reconnect loop
        DevLog.i("session", "disconnect (screen closed)")
        stopMic(notifyPc = true)
        val s = session
        session = 0
        stopAudio()
        if (s != 0L) thread { Core.disconnect(s) }
        synchronized(decLock) { decoder?.release(); decoder = null }
        super.onDestroy()
    }

    // ------------------------------------------------------------- picture --

    /** Where the picture is laid out before any zoom (known here before Android has laid it out). */
    private var picL = 0
    private var picT = 0
    private var picW = 0
    private var picH = 0
    /** The zoom at which the picture covers the screen from top to bottom ("filled", upright). */
    private var fillZoom = 1f
    /** Upright, the filled view is still to be set: once the screen has its upright size. */
    private var fillDue = false

    private fun fitVideo() {
        val w = root.width
        val h = root.height
        if (w == 0 || h == 0) return
        // As large as fits, centred, both ways up.
        val scale = min(w / videoW.toFloat(), h / videoH.toFloat())
        val vw = (videoW * scale).toInt()
        val vh = (videoH * scale).toInt()
        val left = (w - vw) / 2
        val top = (h - vh) / 2
        val moved = vw != picW || vh != picH || left != picL || top != picT
        // An enlarged upright view keeps its place when the screen or the PC's picture changes shape.
        val keep = moved && portrait && h > w && !typing && !fillDue && picW > 0 && zoom > 1.01f
        val wasFilled = keep && isFilled()
        if (keep && !following) { cursorX = shownX(); cursorY = shownY() }
        // A new picture size while typing: the place saved for after typing belongs to the old one.
        if (typing && (vw != picW || vh != picH)) savedCam = null
        picL = left; picT = top; picW = vw; picH = vh
        fillZoom = h / vh.toFloat()
        // Placed with margins, not centred by the box: the box gets shorter while typing upright
        // and the picture must not hop with it.
        val lp = video.layoutParams as FrameLayout.LayoutParams
        val grav = Gravity.TOP or Gravity.LEFT
        if (lp.width != vw || lp.height != vh || lp.gravity != grav || lp.leftMargin != left || lp.topMargin != top) {
            lp.width = vw; lp.height = vh; lp.gravity = grav
            lp.leftMargin = left; lp.topMargin = top
            video.layoutParams = lp
        }
        applyBox()
        video.pivotX = 0f; video.pivotY = 0f
        updateSpeed()
        if (keep) {
            camAnim?.cancel()
            if (wasFilled) zoom = fillZoom else zoom = zoom.coerceAtMost(maxZoom())
            applyCamera()
        }
        if (fillDue && portrait && h > w && format != null) {
            fillDue = false
            if (!typing) fillView(animate = false)
        }
        root.post { if (typing && moved) retarget() else if (following) applyCamera() else placePointer() }
    }

    /** Sliding across the picture moves the cursor across the PC screen, times the speed setting. */
    private fun updateSpeed() {
        if (picW > 0) {
            val s = videoW / picW.toFloat()
            gestures.speed = s * store.pointerSpeed
            gestures.scrollScale = s
            gestures.scrollSpeed = store.scrollSpeed
            gestures.scrollInverted = store.scrollInverted
        }
    }

    private fun maxZoom() = if (portrait) max(5f, 2f * fillZoom) else 5f
    private fun isFilled() = abs(zoom - fillZoom) < 0.01f
    /** The spot of the PC screen (0 to 1) in the middle of what is shown. */
    private fun shownX() = ((areaW() / 2f - picL - video.translationX) / (zoom * picW)).coerceIn(0f, 1f)
    private fun shownY() = ((areaH() / 2f - picT - video.translationY) / (zoom * picH)).coerceIn(0f, 1f)

    private fun logView(name: String, z: Float) = DevLog.i("session", "upright view $name zoom=${two(z)}")

    /** Upright: the picture fills the screen, on the PC's pointer (or the middle) unless already following one. */
    private fun fillView(animate: Boolean) {
        camAnim?.cancel()
        if (!following) {
            cursorX = if (pcCursorKnown) pcX else 0.5f
            cursorY = if (pcCursorKnown) pcY else 0.5f
        }
        following = !touchMode
        logView("filled", fillZoom)
        if (animate) animateCamera(fillZoom, camTx(fillZoom, cursorX), camTy(fillZoom, cursorY))
        else { zoom = fillZoom; applyCamera() }
    }

    /** The "Fit" button: sideways the whole picture; upright it switches between the whole PC screen and filled. */
    private fun fit() {
        if (!portrait) resetZoom()
        else if (!isFilled()) fillView(animate = true)
        else {
            logView("whole", 1f)
            animateCamera(1f, clampTx(0f, 1f), clampTy(0f, 1f)) { resetZoom() }
        }
    }

    /**
     * Trackpad mode, upright and enlarged: the view must follow the pointer from now on, from the
     * PC's pointer when known, else from the middle of what is shown.
     */
    private fun followFromHere() {
        cursorX = if (pcCursorKnown) pcX else shownX()
        cursorY = if (pcCursorKnown) pcY else shownY()
        following = true
        animateCamera(zoom, camTx(zoom, cursorX), camTy(zoom, cursorY))
    }

    override fun zoom(factor: Float, focusX: Float, focusY: Float, panX: Float, panY: Float) {
        val newZoom = (zoom * factor).coerceIn(1f, maxZoom())
        if (portrait) {
            camAnim?.cancel()   // the fingers take over from a slide of the view
            // Pinched all the way out: the whole PC screen, in either mode.
            if (newZoom <= 1.01f && (!touchMode || factor < 1f)) {
                if (zoom > 1.01f) logView("whole", 1f)
                resetZoom()
                // While typing the picture goes in the middle of the room above the keys, not of the screen.
                if (typing) {
                    video.translationX = clampTx(0f, 1f); video.translationY = clampTy(0f, 1f)
                    placePointer()
                }
                return
            }
        }
        if (!touchMode && picW > 0) {
            if (newZoom <= 1.01f) { resetZoom(); return }
            if (!following) {
                // Zooming in starts at the PC's pointer when the PC tells the phone where it is.
                // An older PC doesn't, so the pointer goes to the spot between the fingers.
                if (pcCursorKnown) {
                    cursorX = pcX; cursorY = pcY
                } else {
                    cursorX = ((focusX - picL - video.translationX) / (zoom * picW)).coerceIn(0f, 1f)
                    cursorY = ((focusY - picT - video.translationY) / (zoom * picH)).coerceIn(0f, 1f)
                }
                following = true
            }
            zoom = newZoom
            applyCamera()
            // Two fingers sliding move the picture, and the cursor in the middle goes with it.
            moveCursor(-panX / (zoom * picW), -panY / (zoom * picH))
            return
        }
        val localX = (focusX - picL - video.translationX) / zoom
        val localY = (focusY - picT - video.translationY) / zoom
        var tx = focusX - picL - newZoom * localX + panX
        var ty = focusY - picT - newZoom * localY + panY
        tx = clampTx(tx, newZoom)
        ty = clampTy(ty, newZoom)
        zoom = newZoom
        video.scaleX = zoom; video.scaleY = zoom
        video.translationX = tx; video.translationY = ty
        placePointer()
    }

    /**
     * Trackpad mode while zoomed in: the phone tracks the cursor itself (0–1 across the PC
     * screen), sends its exact position, and keeps it in the middle of the phone screen by
     * moving the picture in the same frame as the finger. Near the edges of the PC screen the
     * picture stops and the cursor moves instead. A PC from 0.4 on leaves its pointer out of
     * the video, so the phone draws it, right where it is now, and nothing lags behind.
     */
    private var following = false
    private var cursorX = 0.5f
    private var cursorY = 0.5f
    /** When the finger last moved the cursor (uptime ms). */
    private var lastLocalMove = 0L

    /** Where the PC says its pointer is (only PCs from 0.4 on say). */
    private var pcCursorKnown = false
    private var pcX = 0.5f
    private var pcY = 0.5f
    private var pcVisible = true
    /** The PC screen's width in pointer pixels, to size the pointer against the picture. */
    private var pointerScreenW = 0

    private fun moveCursor(dx: Float, dy: Float) {
        cursorX = (cursorX + dx).coerceIn(0f, 1f)
        cursorY = (cursorY + dy).coerceIn(0f, 1f)
        lastLocalMove = android.os.SystemClock.uptimeMillis()
        if (session != 0L) Core.pointerTo(session, cursorX, cursorY)
        applyCamera()
    }

    private fun pcCursor(c: Event.Cursor) {
        // Only when it changes: a pointer the PC stops reporting is one the phone stops drawing.
        if (c.visible != pcVisible || !pcCursorKnown) DevLog.i("pointer", "PC says its pointer is ${if (c.visible) "visible" else "not visible"} at ${"%.3f".format(c.x)}, ${"%.3f".format(c.y)}")
        val first = !pcCursorKnown
        pcCursorKnown = true
        pcX = c.x.coerceIn(0f, 1f); pcY = c.y.coerceIn(0f, 1f); pcVisible = c.visible
        // The PC's word only counts once the finger has rested, so it never fights the finger
        // (its reports run a little behind). Then a mouse moved at the PC moves the view too.
        if (following && android.os.SystemClock.uptimeMillis() - lastLocalMove > 300) {
            cursorX = pcX; cursorY = pcY
            // The first word can be far from where the view went filled (the middle): slide there.
            if (first && camAnim?.isRunning != true) animateCamera(zoom, camTx(zoom, cursorX), camTy(zoom, cursorY)) { applyCamera() }
            else applyCamera()
        } else placePointer()
    }

    /** Typing: the keyboard is open and the picture sits on the cursor in the room left above the keys. */
    private var typing = false
    private class SavedCam(val zoom: Float, val filled: Boolean, val following: Boolean, val cx: Float, val cy: Float, val tx: Float, val ty: Float)
    private var savedCam: SavedCam? = null
    private var camAnim: ValueAnimator? = null

    /** Vertical middle of the room the picture has: the whole screen, or what is above the keys while typing. */
    private fun camCentreY(): Float =
        if (typing) min(areaH(), (root.height - imeBottom - keysView.height).coerceAtLeast(0).toFloat()) / 2f else areaH() / 2f

    /** Size of the picture's area: the whole screen; upright while typing, the room above the keys. */
    private fun areaW() = root.width.toFloat()
    private fun areaH() = if (portrait && typing) boxH().toFloat() else root.height.toFloat()

    /**
     * The vertical margin at the top and bottom of the picture's area. The follow camera keeps the
     * cursor inside it (dynamic) so it never hides behind the notch or the rounded corners, and
     * lets the picture come down a little past the edge when the cursor reaches an extreme.
     */
    private val edgeMargin: Float
        get() = (32 * resources.displayMetrics.density)

    /** Height of the room above the keys bar (never less than the picture itself). */
    private fun boxH(): Int = max(picH, root.height - imeBottom - keysView.height)

    private fun applyBox() {
        val lp = videoBox.layoutParams as FrameLayout.LayoutParams
        val h = if (portrait && typing) boxH() else -1
        if (lp.height != h) { lp.height = h; videoBox.layoutParams = lp }
    }

    /** Zoom while typing: PC text about as large as the phone's own (a 13 px letter about 10 dp), 2x to 5x. */
    private fun typingZoom(): Float {
        val pcW = if (pointerScreenW > 0) pointerScreenW else videoW
        if (picW == 0 || pcW <= 0) return 2f
        val z = (10f * resources.displayMetrics.density * pcW / (13f * picW)).coerceIn(2f, 5f)
        // Upright the picture also has to cover the room above the keys, with no empty band.
        return if (portrait && picH > 0) max(z, boxH() / picH.toFloat()) else z
    }

    /**
     * Keeps the picture covering its area (offset `o` of the picture in the area, size `s`, area
     * size `a`, zoom `z`): the translation `t` is limited so no empty band shows. A picture
     * smaller than its area (sideways bars at 1x) stays centred.
     */
    private fun clampT(t: Float, o: Float, s: Float, a: Float, z: Float): Float {
        val c = z * s
        if (c <= a + 0.5f) return (a - c) / 2f - o
        return t.coerceIn(a - c - o, -o)
    }
    private fun clampTx(t: Float, z: Float): Float {
        val m = edgeMargin
        return if (m > 0f && !typing)
            clampT(t - m, picL.toFloat(), picW.toFloat(), areaW() - 2f * m, z) + m
        else clampT(t, picL.toFloat(), picW.toFloat(), areaW(), z)
    }
    private fun clampTy(t: Float, z: Float): Float {
        val m = edgeMargin
        return if (m > 0f && !typing)
            clampT(t - m, picT.toFloat(), picH.toFloat(), areaH() - 2f * m, z) + m
        else clampT(t, picT.toFloat(), picH.toFloat(), areaH(), z)
    }

    /** Dynamic: keep the picture covering, the cursor staying `edgeMargin` inside the edges. */
    private fun camTx(z: Float, cx: Float): Float {
        val t = areaW() / 2f - picL - z * cx * picW
        return if (store.fixedCursor) t else clampTx(t, z)
    }
    private fun camTy(z: Float, cy: Float): Float {
        val t = camCentreY() - picT - z * cy * picH
        return if (store.fixedCursor) t else clampTy(t, z)
    }

    /** Centres the picture on the cursor. */
    private fun applyCamera() {
        if (camAnim?.isRunning == true) return
        video.scaleX = zoom; video.scaleY = zoom
        video.translationX = camTx(zoom, cursorX)
        video.translationY = camTy(zoom, cursorY)
        placePointer()
    }

    /** Slides and zooms the picture to a new place without a jump. */
    private fun animateCamera(z: Float, tx: Float, ty: Float, end: (() -> Unit)? = null) {
        camAnim?.cancel()
        val z0 = zoom; val x0 = video.translationX; val y0 = video.translationY
        val a = ValueAnimator.ofFloat(0f, 1f)
        a.duration = 250
        a.interpolator = DecelerateInterpolator()
        a.addUpdateListener {
            val f = it.animatedFraction
            zoom = z0 + (z - z0) * f
            video.scaleX = zoom; video.scaleY = zoom
            video.translationX = x0 + (tx - x0) * f
            video.translationY = y0 + (ty - y0) * f
            placePointer()
        }
        a.addListener(object : AnimatorListenerAdapter() {
            var cancelled = false
            override fun onAnimationCancel(an: Animator) { cancelled = true }
            override fun onAnimationEnd(an: Animator) {
                if (cancelled) return
                zoom = z
                video.scaleX = zoom; video.scaleY = zoom
                video.translationX = tx; video.translationY = ty
                end?.invoke()
            }
        })
        camAnim = a
        a.start()
    }

    private fun enterTyping(rotated: Boolean = false) {
        if (typing || picW == 0 || phase != Phase.Live) return
        savedCam = if (rotated) null else SavedCam(zoom, isFilled(), following, cursorX, cursorY, video.translationX, video.translationY)
        typing = true
        if (!following) {
            if (pcCursorKnown) { cursorX = pcX; cursorY = pcY }
            following = true
        }
        retarget()
    }

    /** Re-aims the picture while typing (keyboard or keys bar changed size). */
    private fun retarget() {
        if (!typing || picW == 0) return
        applyBox()
        val z = typingZoom()
        animateCamera(z, camTx(z, cursorX), camTy(z, cursorY))
    }

    private fun exitTyping() {
        if (!typing) return
        typing = false
        applyBox()
        val s = savedCam
        savedCam = null
        if (s == null) {
            // Rotated while typing: this way up has its own view.
            if (portrait) fillView(animate = true)
            else animateCamera(1f, 0f, 0f) { resetZoom() }
            return
        }
        // Upright in Trackpad mode an enlarged view stays on the pointer, wherever typing left it.
        if (portrait && !touchMode && s.zoom > 1.01f) {
            val z = if (s.filled) fillZoom else s.zoom
            following = true
            if (s.filled) logView("filled", z)
            animateCamera(z, camTx(z, cursorX), camTy(z, cursorY))
            return
        }
        // Never further than the picture now reaches.
        animateCamera(s.zoom, clampTx(s.tx, s.zoom), clampTy(s.ty, s.zoom)) {
            following = s.following; cursorX = s.cx; cursorY = s.cy
            if (s.zoom <= 1.01f) {
                if (portrait) logView("whole", 1f)
                resetZoom()
            } else placePointer()
        }
    }

    /** Draws the PC's pointer where it is in the picture as it is shown now. */
    private fun placePointer() {
        if (!pointer.hasShape || picW == 0 || pointerScreenW <= 0) return
        val x = if (following) cursorX else pcX
        val y = if (following) cursorY else pcY
        val sx = picL + video.translationX + zoom * x * picW
        val sy = picT + video.translationY + zoom * y * picH
        val scale = zoom * picW / pointerScreenW.toFloat()
        pointer.place(sx, sy, scale, pcVisible && (pcCursorKnown || following) && phase == Phase.Live)
    }

    private fun resetZoom() {
        camAnim?.cancel(); camAnim = null
        following = false
        zoom = 1f
        video.scaleX = 1f; video.scaleY = 1f
        video.translationX = 0f; video.translationY = 0f
        placePointer()
    }

    override fun isZoomed() = zoom > 1.01f
    override fun canMoveUpDown() = zoom * picH > areaH() + 1f

    // -------------------------------------------------------------- input --

    override fun move(dx: Float, dy: Float) {
        // dx/dy are PC pixels of the video picture; tracked positions are 0–1 across it.
        if (following) moveCursor(dx / zoom / videoW, dy / zoom / videoH)
        else if (session != 0L) Core.pointerMove(session, dx / zoom, dy / zoom)
    }

    override fun moveTo(viewX: Float, viewY: Float) {
        if (session == 0L || picW == 0) return
        val x = (viewX - picL - video.translationX) / (zoom * picW)
        val y = (viewY - picT - video.translationY) / (zoom * picH)
        Core.pointerTo(session, x.coerceIn(0f, 1f), y.coerceIn(0f, 1f))
        // Show the pointer there at once; the PC's own report follows.
        if (pcCursorKnown) { pcX = x.coerceIn(0f, 1f); pcY = y.coerceIn(0f, 1f) }
        if (following) { cursorX = x.coerceIn(0f, 1f); cursorY = y.coerceIn(0f, 1f) }
        placePointer()
    }

    override fun button(code: Int, pressed: Boolean) {
        if (pressed) DevLog.i("touch", "click button=$code mode=${if (touchMode) "touch" else "trackpad"}")
        if (session != 0L) Core.button(session, code, pressed)
        // A tap while a text box on the PC has focus (it already had it, or the tap moved between two
        // boxes, which the PC doesn't report as a change): ask for the keyboard (it opens once the thumb rests).
        if (!pressed && code == LEFT_BUTTON && pcTextFocus) askKeyboard()
    }

    /**
     * The one rule for opening the keyboard by itself: automatic keyboard on, the PC says a text box has
     * focus, a tap or a change of text focus asked for it, no finger on the screen and none for 700 ms,
     * and the gesture that asked was not a drag. A new finger before it opens cancels the ask.
     */
    private fun askKeyboard() {
        if (!autoKb || !pcTextFocus || keysVisible) return
        kbAsked = true
        ui.removeCallbacks(kbOpen)
        if (!fingerDown) ui.postDelayed(kbOpen, maxOf(0L, lastTouchEnd + KB_REST_MS - SystemClock.uptimeMillis()))
    }

    private fun openAskedKeyboard() {
        if (!kbAsked) return
        kbAsked = false
        if (phase == Phase.Live && !fingerDown && autoKb && pcTextFocus && !keysVisible) {
            setKeyboard(true, auto = true)
            DevLog.i("textfocus", "opened keyboard (a text box has focus and the finger rested)")
        }
    }

    private fun cancelKeyboardAsk(why: String?) {
        ui.removeCallbacks(kbOpen)
        if (kbAsked && why != null) DevLog.i("textfocus", "keyboard not opened: $why")
        kbAsked = false
    }

    override fun touchDown() {
        fingerDown = true
        cancelKeyboardAsk("finger back on the screen")
    }

    override fun touchesUp(wasDrag: Boolean) {
        fingerDown = false
        lastTouchEnd = SystemClock.uptimeMillis()
        if (wasDrag) cancelKeyboardAsk("that was a drag")
        else if (kbAsked) { ui.removeCallbacks(kbOpen); ui.postDelayed(kbOpen, KB_REST_MS) }
    }

    override fun scroll(dx: Float, dy: Float) {
        if (session != 0L) Core.scroll(session, dx, dy)
    }

    override fun longPressTimer(start: Boolean) {
        ui.removeCallbacks(longPress)
        if (start) ui.postDelayed(longPress, ViewConfiguration.getLongPressTimeout().toLong())
    }

    override fun typed(text: String) {
        if (session == 0L) return
        if (ctrl || alt || meta) {
            val code = text.firstOrNull()?.let { Keys.forChar(it) }
            if (code != null) { tap(code); return }
        }
        noteTyped(text)
        Core.text(session, text)
    }

    override fun key(code: Int) {
        if (session == 0L) return
        when (code) {
            Keys.BACKSPACE -> noteTyped(null)
            Keys.SPACE -> noteTyped(" ")
        }
        tap(code)
    }

    /** Remembers what was typed for the blue strip (text only in memory; null = Backspace). */
    private fun noteTyped(text: String?) {
        if (!keysVisible) return
        typedText = if (text == null) typedText.dropLast(1) else (typedText + text).takeLast(40)
        ui.removeCallbacks(typedClear)
        ui.postDelayed(typedClear, 8000)
    }

    /** Presses and releases a key, holding any sticky modifiers, then releases them. */
    private fun tap(code: Int) {
        val mods = buildList {
            if (ctrl) add(Keys.LEFTCTRL)
            if (alt) add(Keys.LEFTALT)
            if (meta) add(Keys.LEFTMETA)
        }
        mods.forEach { Core.key(session, it, true) }
        Core.key(session, code, true)
        Core.key(session, code, false)
        mods.reversed().forEach { Core.key(session, it, false) }
        ctrl = false; alt = false; meta = false
    }

    /**
     * Presses and releases a key with exactly these modifiers. The sticky Ctrl/Alt/Super keys are
     * left alone: they don't mix in, and they're still there after (unlike [tap], which uses them).
     */
    private fun tapMods(mods: List<Int>, code: Int) {
        mods.forEach { Core.key(session, it, true) }
        Core.key(session, code, true)
        Core.key(session, code, false)
        mods.reversed().forEach { Core.key(session, it, false) }
    }

    /** Back closes what's open first, then the session. */
    private fun back() {
        when {
            showQuality -> { showQuality = false; updateLayers() }
            showHelp -> { showHelp = false; store.gestureHelpSeen = true; updateLayers() }
            shortcutMenu || screenMenu -> { shortcutMenu = false; screenMenu = false }
            panelOpen -> { panelOpen = false; shortcutMenu = false; screenMenu = false }
            keysVisible -> setKeyboard(false)
            phase != Phase.Live -> finish()
            else -> finish()
        }
    }

    /** A hardware keyboard on the phone sends real key codes straight through. */
    @android.annotation.SuppressLint("GestureBackNavigation") // Back is only passed on, see below.
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        // Back goes through onBackPressedDispatcher (Android 16 no longer sends it as a key).
        if (event.keyCode == KeyEvent.KEYCODE_BACK) return super.dispatchKeyEvent(event)
        val sc = event.scanCode
        if (session != 0L && sc > 0 && event.deviceId > 0 && !event.isVirtualHardKey()) {
            when (event.action) {
                KeyEvent.ACTION_DOWN -> if (event.repeatCount == 0) Core.key(session, sc, true)
                KeyEvent.ACTION_UP -> Core.key(session, sc, false)
            }
            return true
        }
        // Keys without a hardware code (some keyboards, accessibility tools).
        if (session != 0L && event.action == KeyEvent.ACTION_DOWN) {
            val code = Keys.forAndroid(event.keyCode)
            if (code != null) { key(code); return true }
            if (event.unicodeChar != 0) { typed(event.unicodeChar.toChar().toString()); return true }
        }
        return super.dispatchKeyEvent(event)
    }

    private fun KeyEvent.isVirtualHardKey() = (flags and KeyEvent.FLAG_VIRTUAL_HARD_KEY) != 0 ||
        (flags and KeyEvent.FLAG_SOFT_KEYBOARD) != 0

    // ------------------------------------------------------------ compose --

    private val glass = Color(0xE61C1C22)

    @Composable
    private fun EdgeHandleAndPanel() {
        if (phase != Phase.Live) return
        var containerHeightPx by remember { mutableFloatStateOf(0f) }
        val handleHeightPx = with(LocalDensity.current) { 44.dp.toPx() }
        var handleYPx by remember { mutableFloatStateOf(0f) }
        var cardHeightPx by remember { mutableFloatStateOf(0f) }
        LaunchedEffect(containerHeightPx) {
            if (containerHeightPx > 0f) {
                val maxY = (containerHeightPx - handleHeightPx).coerceAtLeast(0f)
                handleYPx = (handleYFraction * maxY).coerceIn(0f, maxY)
            }
        }
        // While typing the handle and the controls stay above the keys, and go back to their place afterwards.
        val roomPx = min(containerHeightPx, keysTopPx)
        Box(Modifier.fillMaxSize().onSizeChanged { containerHeightPx = it.height.toFloat() }) {
            AnimatedVisibility(panelOpen, enter = fadeIn(), exit = fadeOut()) {
                Box(
                    Modifier.fillMaxSize().background(Color(0x73000000)).clickable {
                        panelOpen = false; shortcutMenu = false; screenMenu = false
                    },
                )
            }
            // The card sits next to the handle, centred on it as far as the screen allows.
            val gap = with(LocalDensity.current) { 8.dp.toPx() }
            val cardY = if (containerHeightPx > 0f)
                (handleYPx + handleHeightPx / 2 - cardHeightPx / 2)
                    .coerceIn(gap, (roomPx - cardHeightPx - gap).coerceAtLeast(gap))
            else 0f
            AnimatedVisibility(
                visible = panelOpen,
                enter = fadeIn() + slideInHorizontally(initialOffsetX = { it / 4 }),
                exit = fadeOut() + slideOutHorizontally(targetOffsetX = { it / 4 }),
                modifier = Modifier.align(Alignment.TopEnd).offset { IntOffset(0, cardY.roundToInt()) }
                    .padding(horizontal = 12.dp)
                    .onSizeChanged { cardHeightPx = it.height.toFloat() },
            ) {
                // 400 dp wide, or all but the margins on an upright phone.
                ControlsCard(
                    Modifier.width(400.dp)
                        .heightIn(max = with(LocalDensity.current) { (containerHeightPx - 2 * gap).toDp() }),
                )
            }
            if (!panelOpen && containerHeightPx > 0f) {
                // Compose widens a touch area under 48 dp on every side. The handle takes only its own box,
                // so a tap on the picture beside it goes to the PC.
                val usual = LocalViewConfiguration.current
                val ownBoxOnly = remember(usual) {
                    object : ComposeViewConfiguration by usual {
                        override val minimumTouchTargetSize: DpSize get() = DpSize.Zero
                    }
                }
                CompositionLocalProvider(LocalViewConfiguration provides ownBoxOnly) {
                    Box(
                        Modifier
                            .align(Alignment.TopEnd)
                            .offset { IntOffset(0, min(handleYPx, roomPx - handleHeightPx).coerceAtLeast(0f).roundToInt()) }
                            .width(36.dp).height(44.dp)
                            .semantics { contentDescription = "Controls"; role = Role.Button }
                            .pointerInput(Unit) {
                                awaitEachGesture {
                                    val down = awaitFirstDown(requireUnconsumed = false)
                                    down.consume()
                                    var dragging = false
                                    var totalDy = 0f
                                    while (true) {
                                        val event = awaitPointerEvent()
                                        val change = event.changes.firstOrNull() ?: break
                                        if (!change.pressed) {
                                            if (!dragging) panelOpen = true
                                            else {
                                                val maxY = (containerHeightPx - handleHeightPx).coerceAtLeast(1f)
                                                handleYFraction = (handleYPx / maxY).coerceIn(0f, 1f)
                                                store.handleYFraction = handleYFraction
                                                DevLog.i("panel", "handle drag end y=${"%.2f".format(handleYFraction)}")
                                            }
                                            break
                                        }
                                        val dy = change.position.y - change.previousPosition.y
                                        totalDy += dy
                                        if (!dragging && abs(totalDy) > viewConfiguration.touchSlop) dragging = true
                                        if (dragging) {
                                            change.consume()
                                            val lowest = min(containerHeightPx, keysTopPx) - handleHeightPx
                                            if (lowest > 0f) handleYPx = (min(handleYPx, lowest) + dy).coerceIn(0f, lowest)
                                        }
                                    }
                                }
                            },
                        contentAlignment = Alignment.CenterEnd,
                    ) {
                        Box(
                            Modifier.width(10.dp).fillMaxHeight()
                                .clip(RoundedCornerShape(topStart = 8.dp, bottomStart = 8.dp))
                                .background(Color(0x38FFFFFF)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Column(verticalArrangement = Arrangement.spacedBy(4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                                repeat(3) { Box(Modifier.size(width = 2.dp, height = 7.dp).background(Color(0x99FFFFFF), RoundedCornerShape(1.dp))) }
                            }
                        }
                    }
                }
            }
            // The microphone at the camera hole: a soft green ring while it's live. A tap there
            // mutes it, and (with the ring gone) a tap turns it back on. Phones without a hole
            // get a small green dot at the top while it's live.
            val hole = remember(portrait) { cameraHole() }
            if (!panelOpen && (micOn || (hole != null && canMic))) {
                val d = LocalDensity.current
                // Phones report the hole as a box (Samsung: as wide as the hole, taller); its middle is the hole's.
                val px = hole?.let { it.width() + 10 }
                val size = with(d) { px?.toDp() ?: 16.dp }
                val x = with(d) { hole?.let { (it.centerX() - window.decorView.width / 2f).toDp() } ?: 0.dp }
                val y = with(d) { hole?.let { (it.centerY() - px!! / 2f + 2f).toDp() } ?: 4.dp }
                Box(
                    Modifier.align(Alignment.TopCenter).offset(x, y).size(size).clip(CircleShape)
                        .then(
                            when {
                                !micOn -> Modifier
                                hole != null -> Modifier.border(3.dp, GoodGreen.copy(alpha = 0.7f), CircleShape)
                                else -> Modifier.background(GoodGreen)
                            },
                        )
                        .semantics {
                            contentDescription = if (micOn) "Mic on · tap to mute" else "Mic off · tap to turn on"
                            role = Role.Button
                        }
                        .clickable { DevLog.i("panel", "microphone=${!micOn} (hole)"); toggleMic() }
                )
            }
            Column(
                Modifier.align(Alignment.TopCenter).padding(top = 12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                TransferPill()
                // Nothing from the PC for a few seconds: say so, without covering the pills above.
                if (noSignal) NoSignalPill(pcName)
            }
        }
    }

    /**
     * The controls: round toggles on top (End Session, automatic keyboard, microphone, the PC's
     * mode), latency and close; then eight options in two rows of four. Shortcuts, the other
     * screens, the PC's other actions and Help are under More.
     */
    @Composable
    private fun ControlsCard(modifier: Modifier) {
        val close = { panelOpen = false; shortcutMenu = false; screenMenu = false }
        LaunchedEffect(Unit) { askPcActions(again = true) }
        Column(
            modifier.clip(RoundedCornerShape(14.dp)).background(glass)
                .pointerInput(Unit) { detectTapGestures { } }
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                HoldToEnd()
                Spacer(Modifier.width(8.dp)); AutoKeyboardButton()
                Spacer(Modifier.width(8.dp)); MicButton()
                if (pcActions.count { it.state != null } >= 2) { Spacer(Modifier.width(8.dp)); ModeButton() }
                Spacer(Modifier.weight(1f))
                if (store.showLatency) LatencyChip()
                IconButton(onClick = close, Modifier.size(36.dp)) { Icon(Icons.Default.Close, "Close", tint = Color.White) }
            }
            Column(
                Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    OptionButton(Icons.Default.Keyboard, "Keyboard", Modifier.weight(1f), active = keysVisible) {
                        setKeyboard(!keysVisible)
                    }
                    OptionButton(
                        if (touchMode) Icons.Default.TouchApp else Icons.Default.Mouse,
                        if (touchMode) "Touch" else "Trackpad",
                        Modifier.weight(1f),
                    ) {
                        touchMode = !touchMode
                        DevLog.i("panel", "mode switch touch=$touchMode")
                        gestures.touchMode = touchMode
                        following = false
                        if (portrait && !touchMode && zoom > 1.01f && !typing) followFromHere()
                        else if (portrait && !touchMode && typing) { following = true; retarget() }
                        else placePointer()
                        store.touchMode = touchMode
                    }
                    OptionButton(Icons.Default.ContentCopy, "Copy", Modifier.weight(1f), tint = GoodGreen) { DevLog.i("panel", "Copy"); panelOpen = false; copyClipboard() }
                    OptionButton(Icons.Default.ContentPaste, "Paste", Modifier.weight(1f), tint = GoodGreen) { DevLog.i("panel", "Paste"); panelOpen = false; pasteClipboard() }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    OptionButton(Icons.Default.UploadFile, "Send File", Modifier.weight(1f)) { DevLog.i("panel", "Send File"); panelOpen = false; sendFiles() }
                    // Only PCs from 0.21 on can open their picker for the phone.
                    if (pcPicksFiles) {
                        OptionButton(Icons.Default.Download, "Get File", Modifier.weight(1f)) { panelOpen = false; getFiles() }
                    }
                    OptionButton(Icons.Default.FitScreen, "Fit", Modifier.weight(1f)) { DevLog.i("panel", "Fit"); fit() }
                    Box(Modifier.weight(1f)) {
                        OptionButton(Icons.Default.MoreHoriz, "More", Modifier.fillMaxWidth()) { shortcutMenu = true }
                        MoreMenu()
                    }
                    OptionButton(Icons.Default.Settings, "Settings", Modifier.weight(1f)) { DevLog.i("panel", "Settings opened"); panelOpen = false; showQuality = true; updateLayers() }
                }
            }
        }
    }

    /** More: the PC's shortcuts, its other screens, its other actions, and Help. */
    @Composable
    private fun MoreMenu() {
        DropdownMenu(expanded = shortcutMenu, onDismissRequest = { shortcutMenu = false }) {
            @Composable
            fun Heading(t: String) = Text(
                t, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary,
                modifier = Modifier.padding(start = 16.dp, top = 8.dp, bottom = 2.dp),
            )
            if (shortcuts.isNotEmpty()) {
                Heading("Shortcuts")
                shortcuts.forEach { n ->
                    DropdownMenuItem(
                        text = { Text(Core.SHORTCUTS[n]) },
                        leadingIcon = { Icon(shortcutIcon(n), null) },
                        onClick = {
                            shortcutMenu = false
                            DevLog.i("panel", "Shortcut $n")
                            if (session != 0L) Core.shortcut(session, n)
                        },
                    )
                }
            }
            if (screens.size >= 2) {
                HorizontalDivider()
                Heading("Screens")
                screens.forEachIndexed { i, sc ->
                    DropdownMenuItem(
                        text = {
                            Column {
                                Text("Screen ${i + 1}: ${sc.width}×${sc.height}")
                                if (sc.name.isNotBlank()) Text(sc.name, style = MaterialTheme.typography.bodySmall)
                            }
                        },
                        leadingIcon = {
                            if (i == currentScreen) Icon(Icons.Default.Check, "Showing") else Icon(Icons.Default.Monitor, null)
                        },
                        onClick = {
                            shortcutMenu = false
                            if (session != 0L && i != currentScreen) {
                                DevLog.i("panel", "Screen $i"); currentScreen = i; resetZoom()
                                if (portrait) fillView(animate = false)
                                Core.chooseScreen(session, i)
                            }
                        },
                    )
                }
            }
            val plain = pcActions.filter { it.state == null || pcActions.count { m -> m.state != null } < 2 }
            if (plain.isNotEmpty()) {
                HorizontalDivider()
                Heading("On the PC")
                plain.forEach { a ->
                    DropdownMenuItem(
                        text = { Text(a.label) },
                        leadingIcon = { Icon(actionIcon(a.id, a.label), null) },
                        enabled = actionRunning == null,
                        onClick = { shortcutMenu = false; runPcAction(a.id, a.label) },
                    )
                }
            }
            HorizontalDivider()
            DropdownMenuItem(
                text = { Text("Help") },
                leadingIcon = { Icon(Icons.AutoMirrored.Filled.HelpOutline, null) },
                onClick = { shortcutMenu = false; DevLog.i("panel", "Help"); panelOpen = false; showHelp = true; updateLayers() },
            )
        }
    }

    /**
     * The PC's mode (AI mode / Game mode) as one round toggle showing the mode it's in.
     * With two modes a tap switches to the other; with more, it lists them.
     */
    @Composable
    private fun ModeButton() {
        val modes = pcActions.filter { it.state != null }
        val now = modes.firstOrNull { it.state == true }
        var menu by remember { mutableStateOf(false) }
        val busy = actionRunning != null
        val purple = Color(0xFF7E57C2)
        val gameColor = Color(0xFFE65100)
        val colour = when {
            now == null -> Color(0x33FFFFFF)
            "game" in "${now.id} ${now.label}".lowercase() -> gameColor
            else -> purple
        }
        Box {
            Box(
                Modifier.size(40.dp)
                    .semantics {
                        contentDescription = "PC mode"
                        stateDescription = now?.label ?: "Unknown"
                        role = Role.Button
                    }
                    .clickable(enabled = !busy) {
                        val others = modes.filter { it != now }
                        if (modes.size == 2 && now != null) runPcAction(others[0].id, others[0].label) else menu = true
                    },
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(34.dp).clip(CircleShape).background(colour), contentAlignment = Alignment.Center) {
                    if (busy) CircularProgressIndicator(Modifier.size(18.dp), color = Color.White, strokeWidth = 2.dp)
                    else Icon(now?.let { actionIcon(it.id, it.label) } ?: Icons.Default.SwapHoriz, null, tint = Color.White, modifier = Modifier.size(20.dp))
                }
            }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                modes.forEach { m ->
                    DropdownMenuItem(
                        text = { Text(m.label) },
                        leadingIcon = { Icon(actionIcon(m.id, m.label), null) },
                        trailingIcon = { if (m.state == true) Icon(Icons.Default.Check, "On") },
                        onClick = { menu = false; if (m.state != true) runPcAction(m.id, m.label) },
                    )
                }
            }
        }
    }

    /** Round "A" keycap beside End Session: automatic keyboard on (check mark) or off (slash). */
    @Composable
    private fun AutoKeyboardButton() {
        val blue = MaterialTheme.colorScheme.primary
        Box(
            Modifier.size(40.dp)
                .semantics {
                    contentDescription = "Automatic keyboard"
                    stateDescription = if (autoKb) "On" else "Off"
                    role = Role.Switch
                }
                .clickable {
                    autoKb = !autoKb
                    store.autoKeyboard = autoKb
                    DevLog.i("panel", "automatic keyboard=$autoKb")
                },
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier.size(34.dp).clip(CircleShape)
                    .then(if (autoKb) Modifier.background(blue) else Modifier.border(2.dp, blue, CircleShape)),
                contentAlignment = Alignment.Center,
            ) {
                // The keycap: a rounded square with "A".
                Box(
                    Modifier.size(20.dp).border(1.5.dp, Color.White, RoundedCornerShape(5.dp)),
                    contentAlignment = Alignment.Center,
                ) { Text("A", color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.Bold) }
                if (autoKb) {
                    Icon(Icons.Default.Check, null, tint = Color.White, modifier = Modifier.align(Alignment.BottomEnd).padding(2.dp).size(11.dp).clip(CircleShape).background(blue))
                } else {
                    Canvas(Modifier.fillMaxSize()) {
                        drawLine(Color.White, Offset(size.width * 0.18f, size.height * 0.82f), Offset(size.width * 0.82f, size.height * 0.18f), strokeWidth = 2.5.dp.toPx())
                    }
                }
            }
        }
    }

    /** Round microphone toggle beside Automatic keyboard: green while sending voice to the PC. */
    @Composable
    private fun MicButton() {
        val alpha = if (canMic) 1f else 0.38f
        Box(
            Modifier.size(40.dp)
                .semantics {
                    contentDescription = "Microphone"
                    stateDescription = if (micOn) "On" else "Off"
                    role = Role.Switch
                }
                .clickable { toggleMic() },
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier.size(34.dp).clip(CircleShape)
                    .then(
                        if (micOn) Modifier.background(GoodGreen)
                        else Modifier.border(2.dp, Color.White.copy(alpha = 0.6f * alpha), CircleShape),
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    if (micOn) Icons.Default.Mic else Icons.Default.MicOff,
                    null,
                    tint = Color.White.copy(alpha = alpha),
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }

    /** A small round End Session button: hold it for 1 s (a ring fills) so it can't end the session by accident. */
    @Composable
    private fun HoldToEnd() {
        val progress = remember { Animatable(0f) }
        val scope = rememberCoroutineScope()
        val haptic = LocalHapticFeedback.current
        Box(
            Modifier.size(40.dp)
                .semantics {
                    contentDescription = "End Session (hold)"
                    customActions = listOf(CustomAccessibilityAction("End Session") { DevLog.i("panel", "End Session (accessibility)"); finish(); true })
                }
                .pointerInput(Unit) {
                    awaitEachGesture {
                        awaitFirstDown(requireUnconsumed = false).consume()
                        val t0 = System.currentTimeMillis()
                        scope.launch { progress.snapTo(0f); progress.animateTo(1f, tween(END_HOLD_MS, easing = LinearEasing)) }
                        val up = withTimeoutOrNull(END_HOLD_MS.toLong()) { waitForUpOrCancellation() }
                        if (up == null && System.currentTimeMillis() - t0 >= END_HOLD_MS - 50) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            DevLog.i("panel", "End Session (held)")
                            finish()
                        } else {
                            scope.launch { progress.animateTo(0f, tween(150)) }
                            if (System.currentTimeMillis() - t0 < 600) toast("Hold to end the session")
                        }
                    }
                },
            contentAlignment = Alignment.Center,
        ) {
            Box(Modifier.size(34.dp).clip(CircleShape).background(Color(0xFFB71C1C)), contentAlignment = Alignment.Center) {
                Icon(Icons.Default.PowerSettingsNew, null, tint = Color.White, modifier = Modifier.size(18.dp))
            }
            Canvas(Modifier.size(40.dp)) {
                val p = progress.value
                if (p > 0f) {
                    val w = 3.dp.toPx()
                    drawArc(Color.White, -90f, 360f * p, false, topLeft = androidx.compose.ui.geometry.Offset(w / 2, w / 2),
                        size = androidx.compose.ui.geometry.Size(size.width - w, size.height - w),
                        style = androidx.compose.ui.graphics.drawscope.Stroke(w, cap = androidx.compose.ui.graphics.StrokeCap.Round))
                }
            }
        }
    }

    /** The camera hole at the top of the screen, if the phone has one (in window pixels). */
    private fun cameraHole(): android.graphics.Rect? {
        val c = window.decorView.rootWindowInsets?.displayCutout ?: return null
        return c.boundingRects.firstOrNull { it.top <= 0 && it.width() < window.decorView.width / 3 }
    }

    /** Asks the PC for its actions and modes (on a worker thread; older PCs just have none). */
    private fun askPcActions(again: Boolean = false) {
        if (actionsAsked && !again) return
        val id = intent.getStringExtra("id") ?: return
        actionsAsked = true
        thread {
            val list = try {
                Core.pcActions(Core.client(store), id).lines().filter { it.isNotBlank() }.mapNotNull {
                    val p = it.split("\t")
                    if (p.size < 2) null
                    else PcAct(p[0], p[1], when (p.getOrNull(2)) { "on" -> true; "off" -> false; else -> null })
                }
            } catch (e: Exception) {
                DevLog.i("actions", "none: ${e.message}")
                emptyList()
            }
            runOnUiThread { pcActions = list }
        }
    }

    private fun runPcAction(actionId: String, label: String) {
        val id = intent.getStringExtra("id") ?: return
        if (actionRunning != null) return
        DevLog.i("panel", "PC action $actionId")
        actionRunning = actionId
        toast("$label\u2026")
        thread {
            val msg = try {
                Core.runPcAction(Core.client(store), id, actionId).ifBlank { "$label: done" }
            } catch (e: Exception) {
                DevLog.w("actions", "$actionId failed: ${e.message}")
                "$label didn't work: ${e.message ?: "something went wrong."}"
            }
            runOnUiThread { actionRunning = null; toast(msg); askPcActions(again = true) }
        }
    }

    private fun actionIcon(id: String, label: String): ImageVector {
        val t = "$id $label".lowercase()
        return when {
            "game" in t -> Icons.Default.SportsEsports
            Regex("\\bai\\b").containsMatchIn(t) -> Icons.Default.Psychology
            "sleep" in t || "power" in t || "shut" in t -> Icons.Default.PowerSettingsNew
            else -> Icons.Default.PlayArrow
        }
    }

    @Composable
    private fun OptionButton(
        icon: ImageVector,
        label: String,
        modifier: Modifier = Modifier,
        active: Boolean = false,
        enabled: Boolean = true,
        tint: Color = Color.White,
        onClick: () -> Unit,
    ) {
        val alpha = if (enabled) 1f else 0.38f
        Column(
            modifier.clip(RoundedCornerShape(10.dp))
                .background(if (active) MaterialTheme.colorScheme.primary.copy(alpha = 0.45f) else Color(0x22FFFFFF))
                .clickable(enabled = enabled, onClick = onClick)
                .padding(horizontal = 1.dp, vertical = 7.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(icon, label, tint = tint.copy(alpha = alpha), modifier = Modifier.size(20.dp))
            Spacer(Modifier.height(3.dp))
            // Grows with the phone's text size only as far as five buttons in a row have room for.
            val size = with(LocalDensity.current) { minOf(10.sp.toDp(), 11.5.dp).toSp() }
            Text(label, color = tint.copy(alpha = alpha * 0.9f), fontSize = size, lineHeight = size * 1.2f, maxLines = 2, textAlign = TextAlign.Center)
        }
    }

    private fun shortcutIcon(n: Int): ImageVector = when (n) {
        0 -> Icons.Default.SwapHoriz
        1 -> Icons.Default.Close
        2 -> Icons.Default.Apps
        3 -> Icons.Default.Memory
        4 -> Icons.Default.Lock
        5 -> Icons.Default.Screenshot
        6 -> Icons.Default.SportsEsports
        7 -> Icons.Default.MoreHoriz
        8 -> Icons.Default.DesktopWindows
        else -> Icons.Default.Bolt
    }

    /**
     * Files on their way: the service's own and the session's (older PCs), as one pill
     * with a real Cancel button, 48 dp high to touch.
     */
    @Composable
    private fun TransferPill() {
        val svc = boardItems
        val ses = transfers.values.sortedBy { it.id }
        if (svc.isEmpty() && ses.isEmpty()) return
        val board = svc.firstOrNull()
        val sesT = if (board == null) ses.first() else null
        val name = board?.name ?: sesT!!.name
        val done = board?.done ?: sesT!!.done
        val total = board?.total ?: sesT!!.total
        val incoming = board?.incoming ?: sesT!!.incoming
        val pct = if (total > 0) (done * 100 / total).toInt() else 0
        val more = svc.size + ses.size - 1 + boardWaiting
        Row(
            Modifier.padding(top = 6.dp).widthIn(max = 360.dp).clip(RoundedCornerShape(16.dp)).background(glass)
                .padding(start = 12.dp, end = 4.dp, top = 2.dp, bottom = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(if (incoming) Icons.Default.Download else Icons.Default.Upload, null, tint = Color.White, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text(name, color = Color.White, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            // On its own, so a long name never pushes it out.
            Text(" · $pct%" + if (more > 0) " (+$more)" else "", color = Color.White, fontSize = 13.sp, maxLines = 1)
            Box(
                Modifier.height(48.dp).clip(RoundedCornerShape(12.dp))
                    .clickable {
                        DevLog.i("panel", "Cancel file")
                        if (board != null) TransferBoard.cancel(board.key)
                        else if (sesT != null) Core.cancelTransfer(session, sesT.id)
                    },
                contentAlignment = Alignment.Center,
            ) {
                Text("Cancel", color = Color.White, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 10.dp))
            }
        }
    }

    /** "Nothing from the PC" while the session is live. It takes no touches, so
     * the picture underneath still receives them. */
    @Composable
    private fun NoSignalPill(pcName: String) {
        Row(
            Modifier.padding(top = 6.dp).widthIn(max = 360.dp).clip(RoundedCornerShape(16.dp)).background(glass)
                .padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(9.dp).clip(CircleShape).background(Color(0xFFE53935)))
            Spacer(Modifier.width(8.dp))
            Text("No signal. Waiting for $pcName…", color = Color.White, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }

    @Composable
    private fun LatencyChip() {
        val r = rtt
        val color = when {
            r == null -> Color.Gray
            r < 40 -> GoodGreen
            r < 100 -> WarnAmber
            else -> Color(0xFFE53935)
        }
        Row(Modifier.padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(8.dp).clip(CircleShape).background(color))
            Spacer(Modifier.width(6.dp))
            Text(if (r == null) "–" else "$r ms", color = Color.White, fontSize = 13.sp)
        }
    }

    @Composable
    private fun KeysBar() {
        val slim = !portrait   // sideways the phone keyboard leaves little room: one thin row
        Column(Modifier.fillMaxWidth()) {
            // What the phone has sent lately, so it can be checked even when the PC is slow to show it.
            if (!slim) {
                Text(
                    "Typed: $typedText", color = Color.White, fontSize = 13.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.fillMaxWidth().background(Color(0xFF0D47A1)).padding(horizontal = 10.dp, vertical = 5.dp),
                )
            }
            Row(Modifier.fillMaxWidth().background(glass), verticalAlignment = Alignment.CenterVertically) {
                // Always in reach, whatever the row is scrolled to: closes the keyboard.
                Row(
                    Modifier.padding(start = 6.dp, top = if (slim) 3.dp else 6.dp, bottom = if (slim) 3.dp else 6.dp)
                        .clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.primary)
                        .clickable { setKeyboard(false) }
                        .semantics { contentDescription = "Hide"; role = Role.Button }
                        .padding(horizontal = 12.dp, vertical = if (slim) 5.dp else 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Default.KeyboardHide, null, tint = MaterialTheme.colorScheme.onPrimary, modifier = Modifier.size(20.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Close", color = MaterialTheme.colorScheme.onPrimary, fontWeight = FontWeight.Medium)
                }
                Row(
                    Modifier.weight(1f).horizontalScroll(rememberScrollState()).padding(horizontal = 6.dp, vertical = if (slim) 3.dp else 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (slim && typedText.isNotEmpty()) {
                        Text(
                            "Typed: $typedText", color = Color.White, fontSize = 12.sp, maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.widthIn(max = 220.dp).clip(RoundedCornerShape(8.dp)).background(Color(0xFF0D47A1))
                                .padding(horizontal = 8.dp, vertical = 5.dp),
                        )
                    }
                    KeyChip("Copy", slim = slim) { copyClipboard() }
                    KeyChip("Paste", slim = slim) { pasteClipboard() }
                    KeyChip("Esc", slim = slim) { key(Keys.ESC) }
                    KeyChip("Tab", slim = slim) { key(Keys.TAB) }
                    if (slim) HeldAndArrowKeys { label, on, press -> KeyChip(label, on, slim = true, onClick = press) }
                    KeyChip("Home", slim = slim) { key(Keys.HOME) }
                    KeyChip("End", slim = slim) { key(Keys.END) }
                    KeyChip("PgUp", slim = slim) { key(Keys.PAGEUP) }
                    KeyChip("PgDn", slim = slim) { key(Keys.PAGEDOWN) }
                    KeyChip("Del", slim = slim) { key(Keys.DELETE) }
                    Keys.F.forEachIndexed { i, code -> KeyChip("F${i + 1}", slim = slim) { key(code) } }
                }
            }
            // Upright only four keys fit beside Close, so the ones used all the time get a row of their own.
            if (!slim) {
                Row(
                    Modifier.fillMaxWidth().background(glass).padding(start = 6.dp, end = 6.dp, bottom = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    HeldAndArrowKeys { label, on, press ->
                        KeyChip(label, on, modifier = Modifier.weight(if (label.length > 1) 1.25f else 1f), side = 2.dp, onClick = press)
                    }
                }
            }
        }
    }

    /** Ctrl, Alt and Super (held for the next key) and the arrows, each drawn by [chip]. */
    @Composable
    private fun HeldAndArrowKeys(chip: @Composable (label: String, on: Boolean, press: () -> Unit) -> Unit) {
        chip("Ctrl", ctrl) { ctrl = !ctrl }
        chip("Alt", alt) { alt = !alt }
        chip("Super", meta) { meta = !meta }
        chip("←", false) { key(Keys.LEFT) }
        chip("↑", false) { key(Keys.UP) }
        chip("↓", false) { key(Keys.DOWN) }
        chip("→", false) { key(Keys.RIGHT) }
    }

    @Composable
    private fun KeyChip(label: String, on: Boolean = false, slim: Boolean = false, modifier: Modifier = Modifier, side: Dp = 14.dp, onClick: () -> Unit) {
        Box(
            modifier.clip(RoundedCornerShape(10.dp))
                .background(if (on) MaterialTheme.colorScheme.primary else Color(0x33FFFFFF))
                .clickable { if (SystemClock.uptimeMillis() >= keysFrom) onClick() }
                .padding(horizontal = side, vertical = if (slim) 5.dp else 10.dp),
            contentAlignment = Alignment.Center,
        ) {
            // In a row where every key has its fixed share, very big text would cut "Super" off.
            val size = if (side < 14.dp) with(LocalDensity.current) { minOf(16.sp.toPx(), 15.dp.toPx()).toSp() } else TextUnit.Unspecified
            Text(label, color = Color.White, fontSize = size, fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false)
        }
    }

    @Composable
    private fun Overlay() {
        Box(
            Modifier.fillMaxSize().background(
                when (phase) {
                    Phase.Live -> Color(0x99000000)
                    // A lost connection keeps the last picture, darkened.
                    Phase.Reconnecting -> Color(0xCC000000)
                    else -> Color(0xFF101114)
                },
            ),
        ) {
            when {
                phase == Phase.Connecting -> Centered(pad = 24.dp) {
                    CircularProgressIndicator(color = Color.White)
                    Spacer(Modifier.height(20.dp))
                    Text(message, color = Color.White, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
                    Spacer(Modifier.height(24.dp))
                    TextButton(onClick = { finish() }) { Text("Cancel") }
                }
                phase == Phase.Reconnecting -> Centered(pad = 24.dp) {
                    CircularProgressIndicator(color = Color.White)
                    Spacer(Modifier.height(20.dp))
                    Text(message, color = Color.White, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
                    Spacer(Modifier.height(24.dp))
                    TextButton(onClick = { finish() }) { Text("Cancel") }
                }
                phase == Phase.Ended -> Centered(pad = 24.dp) {
                    Icon(Icons.Default.DesktopAccessDisabled, null, tint = Color.White, modifier = Modifier.size(56.dp))
                    Spacer(Modifier.height(16.dp))
                    Text("Disconnected from $pcName", color = Color.White, style = MaterialTheme.typography.titleLarge)
                    Spacer(Modifier.height(8.dp))
                    Text(message, color = Color(0xFFCCCCCC), textAlign = TextAlign.Center, modifier = Modifier.widthIn(max = 520.dp))
                    Spacer(Modifier.height(24.dp))
                    Column(Modifier.widthIn(max = 320.dp).fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Button(onClick = { DevLog.i("session", "reconnect attempt (Try again)"); connect() }, Modifier.fillMaxWidth()) { Text("Try again") }
                        // The PC may be asleep: wake it (MainActivity runs the steps, then connects).
                        val id = intent.getStringExtra("id")
                        if (id != null && store.pcs().any { it.id == id && it.macs.isNotEmpty() }) {
                            FilledTonalButton(onClick = {
                                startActivity(
                                    Intent(this@SessionActivity, MainActivity::class.java)
                                        .putExtra("wake", id)
                                        .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
                                )
                                finish()
                            }, Modifier.fillMaxWidth()) {
                                Icon(Icons.Default.PowerSettingsNew, null)
                                Spacer(Modifier.width(8.dp))
                                Text("Wake PC")
                            }
                        }
                        OutlinedButton(onClick = { finish() }, Modifier.fillMaxWidth()) { Text("Back", color = Color.White) }
                    }
                }
                showQuality -> SessionSettings()
                showHelp -> GestureHelp()
            }
        }
    }

    /**
     * Settings while connected: picture quality and the settings that matter mid-session, all saved
     * like the home screen's Settings (which has the rest: helpers, security, updates).
     */
    @Composable
    private fun SessionSettings() {
        val close = { showQuality = false; updateLayers() }
        var quality by remember { mutableIntStateOf(store.kbps) }
        var fixedCur by remember { mutableStateOf(store.fixedCursor) }
        var speed by remember { mutableFloatStateOf(store.pointerSpeed) }
        var scrollSpeed by remember { mutableFloatStateOf(store.scrollSpeed) }
        var scrollInv by remember { mutableStateOf(store.scrollInverted) }
        var autoMic by remember { mutableStateOf(store.autoMic) }
        var mutePc by remember { mutableStateOf(store.mutePc) }
        var latency by remember { mutableStateOf(store.showLatency) }
        @Composable
        fun Toggle(icon: ImageVector, title: String, note: String?, on: Boolean, set: (Boolean) -> Unit) {
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
                    .toggleable(value = on, role = Role.Switch, onValueChange = set)
                    .padding(vertical = 8.dp, horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(icon, null, Modifier.size(22.dp))
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(title, style = MaterialTheme.typography.bodyLarge)
                    if (note != null) Text(note, style = MaterialTheme.typography.bodySmall)
                }
                Switch(on, null)
            }
        }
        @Composable
        fun Heading(t: String) = Text(
            t, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary,
            modifier = Modifier.padding(start = 8.dp, top = 12.dp, bottom = 2.dp),
        )
        Box(Modifier.fillMaxSize().clickable { close() }, contentAlignment = Alignment.Center) {
            Card(Modifier.widthIn(max = 460.dp).padding(16.dp).clickable(enabled = false) {}) {
                Column(Modifier.padding(16.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Settings", style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f))
                        IconButton(onClick = close) { Icon(Icons.Default.Close, "Close") }
                    }
                    Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
                        Heading("Picture quality")
                        QUALITIES.forEach { (label, kbps, fps) ->
                            Row(
                                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable {
                                    quality = kbps; store.kbps = kbps; store.fps = fps
                                    DevLog.i("panel", "Quality choice $label kbps=$kbps fps=$fps")
                                    if (session != 0L) Core.setQuality(session, kbps, fps)
                                }.padding(vertical = 6.dp, horizontal = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                RadioButton(quality == kbps, null)
                                Spacer(Modifier.width(8.dp))
                                Column {
                                    Text(label, style = MaterialTheme.typography.bodyLarge)
                                    Text(qualityLabel(kbps, fps), style = MaterialTheme.typography.bodySmall)
                                }
                            }
                        }
                        Heading("Pointer and scrolling")
                        Text("Pointer speed", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(start = 8.dp, top = 4.dp))
                        Slider(speed, { speed = it }, valueRange = 0.25f..1.5f, onValueChangeFinished = { store.pointerSpeed = speed }, modifier = Modifier.padding(horizontal = 8.dp))
                        Text("Scroll speed: ${"%.2f".format(scrollSpeed)}x", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(start = 8.dp))
                        Slider(scrollSpeed, { scrollSpeed = it }, valueRange = 0.05f..0.75f, onValueChangeFinished = { store.scrollSpeed = scrollSpeed }, modifier = Modifier.padding(horizontal = 8.dp))
                        Toggle(Icons.Default.ArrowUpward, "Standard scroll direction", "Off: the page follows your fingers", scrollInv) { scrollInv = it; store.scrollInverted = it }
                        Toggle(Icons.Default.Mouse, "Fixed cursor", "The cursor stays in the middle and the picture slides", fixedCur) { fixedCur = it; store.fixedCursor = it }
                        Toggle(Icons.Default.Keyboard, "Open the keyboard automatically", null, autoKb) { autoKb = it; store.autoKeyboard = it }
                        Heading("Sound and info")
                        Toggle(Icons.Default.Mic, "Turn microphone on automatically", "From the next connection", autoMic) { autoMic = it; store.autoMic = it }
                        Toggle(Icons.AutoMirrored.Filled.VolumeOff, "Mute the PC's speakers", "From the next connection", mutePc) { mutePc = it; store.mutePc = it }
                        Toggle(Icons.Default.Speed, "Show connection speed", null, latency) { latency = it; store.showLatency = it }
                        Text(
                            "Wake helpers, lock, and updates are in Settings on the home screen.",
                            style = MaterialTheme.typography.bodySmall,
                            modifier = Modifier.padding(start = 8.dp, top = 12.dp),
                        )
                    }
                }
            }
        }
    }

    @Composable
    private fun GestureHelp() {
        val close = { showHelp = false; store.gestureHelpSeen = true; updateLayers(); maybeAutoStartMic() }
        Box(Modifier.fillMaxSize().clickable { close() }, contentAlignment = Alignment.Center) {
            Card(Modifier.widthIn(max = 640.dp).padding(24.dp).clickable(enabled = false) {}) {
                Column(Modifier.padding(20.dp)) {
                    Text("Controls", style = MaterialTheme.typography.titleLarge)
                    Spacer(Modifier.height(8.dp))
                    // Shrinks to fit short screens and large text, so "Got it" always shows.
                    Column(Modifier.weight(1f, fill = false).heightIn(max = 260.dp).verticalScroll(rememberScrollState())) {
                        GESTURES.forEach { (icon, a, b) ->
                            Row(Modifier.padding(vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                                Icon(icon, null, tint = MaterialTheme.colorScheme.primary)
                                Spacer(Modifier.width(14.dp))
                                Column {
                                    Text(a, fontWeight = FontWeight.Medium)
                                    Text(b, style = MaterialTheme.typography.bodySmall)
                                }
                            }
                        }
                    }
                    Spacer(Modifier.height(12.dp))
                    Button(onClick = close, Modifier.align(Alignment.End)) {
                        Text("Got it")
                    }
                }
            }
        }
    }
}

