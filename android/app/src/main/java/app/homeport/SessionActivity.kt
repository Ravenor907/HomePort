package app.homeport

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color as AColor
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.KeyEvent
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
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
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
class SessionActivity : AppCompatActivity(), Gestures.Output, KeyInput.Sink {
    private enum class Phase { Connecting, Live, Ended }

    private lateinit var store: Store
    private lateinit var root: FrameLayout
    private lateinit var video: SurfaceView
    private lateinit var pointer: PointerView
    private lateinit var keyInput: KeyInput
    private lateinit var gestures: Gestures
    private lateinit var overlayView: ComposeView
    private lateinit var keysView: ComposeView

    @Volatile private var session = 0L
    /** Each connection attempt gets a number; an old attempt's thread stops when it changes. */
    @Volatile private var attempt = 0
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
    private var rtt by mutableStateOf<Int?>(null)
    private var panelOpen by mutableStateOf(false)
    private var handleYFraction by mutableFloatStateOf(0.5f)
    private var keysVisible by mutableStateOf(false)
    private var touchMode by mutableStateOf(false)
    private var showQuality by mutableStateOf(false)
    /** Shortcuts the PC offers (by number, see Core.SHORTCUTS); PCs before 0.6 offer none. */
    private var shortcuts by mutableStateOf<List<Int>>(emptyList())
    private var shortcutMenu by mutableStateOf(false)
    /** The PC's screens when it has more than one, and which one is showing. */
    private var screens by mutableStateOf<List<Event.ScreenInfo>>(emptyList())
    private var currentScreen by mutableIntStateOf(0)
    private var screenMenu by mutableStateOf(false)
    /** Plays the PC's sound (UI thread only). */
    private var audio: AudioPlayer? = null
    private var showHelp by mutableStateOf(false)
    private var ctrl by mutableStateOf(false)
    private var alt by mutableStateOf(false)
    private var meta by mutableStateOf(false)
    /** Files on their way, by transfer id. */
    private val transfers = mutableStateMapOf<Int, Event.Transfer>()
    /** The file picker is open: leaving for it must not end the session. */
    private var picking = false
    private val clipboard by lazy { getSystemService(ClipboardManager::class.java) }

    private val pickFiles = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        picking = false
        val s = session
        if (s == 0L || uris.isEmpty()) return@registerForActivityResult
        val app = applicationContext
        thread {
            val files = uris.map { Files.open(app, it) }
            runOnUiThread {
                if (files.any { it == null }) toast("Couldn't open a file to send.")
                for (f in files.filterNotNull()) {
                    // Only hand files to the session they were picked for.
                    if (session == s) Core.sendFile(s, f.fd, f.name, f.size) else Files.discard(f)
                }
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        DevLog.init(this)
        store = Store(this)
        handleYFraction = store.handleYFraction
        pcName = intent.getStringExtra("name") ?: "your PC"
        touchMode = store.touchMode
        showHelp = !store.gestureHelpSeen
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }

        gestures = Gestures(this, this).apply { touchMode = this@SessionActivity.touchMode }
        root = FrameLayout(this).apply { setBackgroundColor(AColor.BLACK) }
        video = SurfaceView(this)
        root.addView(video, FrameLayout.LayoutParams(-1, -1, Gravity.CENTER))
        pointer = PointerView(this)
        root.addView(pointer, FrameLayout.LayoutParams(-1, -1))
        keyInput = KeyInput(this, this)
        root.addView(keyInput, FrameLayout.LayoutParams(1, 1))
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
            val ime = WindowInsetsCompat.toWindowInsetsCompat(insets).getInsets(WindowInsetsCompat.Type.ime()).bottom
            (keysView.layoutParams as FrameLayout.LayoutParams).bottomMargin = ime
            keysView.requestLayout()
            insets
        }
        video.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(h: SurfaceHolder) {
                synchronized(decLock) {
                    decoder?.release()
                    decoder = Decoder(h.surface)
                }
                // A new surface needs the decoder set up again and a full picture.
                format?.let {
                    applyFormat(it)
                    if (session != 0L) Core.requestKeyframe(session)
                }
            }
            override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, hh: Int) {}
            override fun surfaceDestroyed(h: SurfaceHolder) {
                synchronized(decLock) { decoder?.release(); decoder = null }
            }
        })
        root.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> fitVideo() }
        updateLayers()
        connect()
    }

    /** Shows the full-screen layer only when it has something to show, so it never blocks touches. */
    private fun updateLayers() {
        val needOverlay = phase != Phase.Live || showQuality || showHelp
        overlayView.visibility = if (needOverlay) View.VISIBLE else View.GONE
        keysView.visibility = if (keysVisible && phase == Phase.Live) View.VISIBLE else View.GONE
    }


    // ------------------------------------------------------------- network --

    private fun connect() {
        val id = intent.getStringExtra("id") ?: return finish()
        val my = ++attempt
        // A new connection may be to a PC that draws its own pointer.
        pointer.clear()
        pcCursorKnown = false
        shortcuts = emptyList()
        screens = emptyList()
        phase = Phase.Connecting
        DevLog.i("session", "phase=Connecting attempt=$my pc=$pcName")
        message = "Connecting to $pcName…"
        updateLayers()
        val dm = resources.displayMetrics
        val maxW = max(dm.widthPixels, dm.heightPixels)
        val maxH = min(dm.widthPixels, dm.heightPixels)
        thread(name = "homeport-session") {
            val s = try {
                Core.connect(
                    Core.client(store), id, deviceName(), maxW, maxH, store.kbps, store.fps,
                    Decoder.hasHardwareHevc(), cacheDir.absolutePath, store.mutePc,
                )
            } catch (e: Exception) {
                DevLog.w("session", "connect failed: ${e.message}")
                runOnUiThread { if (attempt == my) end(e.message ?: "Couldn't reach the PC.") }
                return@thread
            }
            if (attempt != my) { Core.disconnect(s); return@thread }
            session = s
            DevLog.i("session", "connected (core session open)")
            while (attempt == my) {
                val bytes = Core.nextEvent(s, 50)
                if (bytes == null) {
                    synchronized(decLock) { decoder?.drain() }
                    continue
                }
                when (val ev = Event.parse(bytes)) {
                    is Event.Frame -> synchronized(decLock) { decoder?.decode(ev.data, ev.offset, ev.ptsUs, ev.keyframe) }
                    is Event.VideoFormat -> runOnUiThread { applyFormat(ev) }
                    is Event.Connected -> runOnUiThread { DevLog.i("session", "host says hello: ${ev.hostName}"); pcName = ev.hostName; message = "Waiting for the picture…" }
                    is Event.Latency -> runOnUiThread { rtt = ev.rttMs }
                    is Event.Notice -> runOnUiThread { DevLog.i("session", "notice: ${ev.text}"); message = ev.text }
                    is Event.Clipboard -> runOnUiThread { clipboardFromPc(ev.text) }
                    is Event.Transfer -> runOnUiThread { transfers[ev.id] = ev }
                    is Event.TransferDone -> runOnUiThread { transferDone(ev) }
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
                        if (attempt == my) shortcuts = ev.shortcuts.filter { it in Core.SHORTCUTS.indices }.distinct()
                    }
                    is Event.Screens -> runOnUiThread {
                        if (attempt == my) { screens = ev.screens; currentScreen = ev.current }
                    }
                    is Event.Closed -> {
                        runOnUiThread { if (attempt == my) end(ev.reason) }
                        break
                    }
                    null -> {}
                }
            }
        }
    }

    /** Stops the sound; its thread is gone when this returns, so the session can be closed. */
    private fun stopAudio() {
        audio?.stop()
        audio = null
    }

    private fun end(reason: String) {
        DevLog.i("session", "phase=Ended reason=$reason")
        val s = session
        session = 0
        stopAudio()
        if (s != 0L) thread { Core.disconnect(s) }
        phase = Phase.Ended
        placePointer()
        message = reason
        keyInput.hide()
        updateLayers()
    }

    private fun applyFormat(f: Event.VideoFormat) {
        format = f
        videoW = f.width; videoH = f.height
        fitVideo()
        synchronized(decLock) {
            val d = decoder ?: return
            d.configure(f.hevc, f.width, f.height, f.fps)
        }
        DevLog.i("session", "video format ${f.width}x${f.height} fps=${f.fps} hevc=${f.hevc}")
        if (phase != Phase.Live) {
            phase = Phase.Live
            DevLog.i("session", "phase=Live")
            updateLayers()
            clipboardToPc()
        }
        updateSpeed()
    }

    override fun onStop() {
        super.onStop()
        // Leaving the app ends the session, so the PC is never left open
        // (except for the file picker, which comes straight back).
        if (!isChangingConfigurations && !picking) finish()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) clipboardToPc()
    }

    // ---------------------------------------------------- clipboard, files --

    private fun clipboardFromPc(text: String) {
        clipboard.setPrimaryClip(ClipData.newPlainText("Copied on $pcName", text))
        store.clipSyncedAt = clipboard.primaryClipDescription?.timestamp ?: System.currentTimeMillis()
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
        if (!text.isNullOrBlank()) Core.clipboard(session, text)
    }

    /**
     * Puts the text copied on the phone on the PC's clipboard and pastes it where the PC's
     * cursor is (Ctrl+V). The PC handles messages in order, so its clipboard is set first.
     */
    private fun pasteClipboard() {
        if (session == 0L) return
        val text = clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString()
        if (text.isNullOrEmpty()) { toast("Nothing is copied on the phone."); return }
        clipboard.primaryClipDescription?.timestamp?.let { store.clipSyncedAt = it }
        Core.clipboard(session, text)
        Core.key(session, Keys.LEFTCTRL, true)
        Core.key(session, Keys.forChar('v')!!, true)
        Core.key(session, Keys.forChar('v')!!, false)
        Core.key(session, Keys.LEFTCTRL, false)
    }

    private fun copyClipboard() {
        if (session == 0L) return
        Core.key(session, Keys.LEFTCTRL, true)
        Core.key(session, Keys.forChar('c')!!, true)
        Core.key(session, Keys.forChar('c')!!, false)
        Core.key(session, Keys.LEFTCTRL, false)
        toast("Copied on the PC")
    }

    private fun sendFiles() {
        picking = true
        pickFiles.launch(arrayOf("*/*"))
    }

    private fun transferDone(ev: Event.TransferDone) {
        transfers.remove(ev.id)
        val app = applicationContext
        when {
            !ev.ok && ev.incoming -> toast("Couldn't receive ${ev.name}: ${ev.detail}")
            !ev.ok -> toast("Couldn't send ${ev.name}: ${ev.detail}")
            ev.incoming -> thread {
                val r = runCatching { Files.saveToDownloads(app, ev.detail, ev.name) }
                runOnUiThread {
                    toast(r.fold({ "Saved ${ev.name} in $it." }, { "Couldn't save ${ev.name}: ${it.message}" }))
                }
            }
            else -> toast("Sent ${ev.name} to $pcName.")
        }
    }

    private fun toast(text: String) = Toast.makeText(applicationContext, text, Toast.LENGTH_LONG).show()

    override fun onDestroy() {
        attempt++
        DevLog.i("session", "disconnect (screen closed)")
        val s = session
        session = 0
        stopAudio()
        if (s != 0L) thread { Core.disconnect(s) }
        synchronized(decLock) { decoder?.release(); decoder = null }
        super.onDestroy()
    }

    // ------------------------------------------------------------- picture --

    private fun fitVideo() {
        val w = root.width
        val h = root.height
        if (w == 0 || h == 0) return
        val scale = min(w / videoW.toFloat(), h / videoH.toFloat())
        val lp = video.layoutParams as FrameLayout.LayoutParams
        val vw = (videoW * scale).toInt()
        val vh = (videoH * scale).toInt()
        if (lp.width != vw || lp.height != vh) {
            lp.width = vw; lp.height = vh; lp.gravity = Gravity.CENTER
            video.layoutParams = lp
        }
        video.pivotX = 0f; video.pivotY = 0f
        updateSpeed(vw)
        // The video's new size is only known after layout.
        root.post { if (following) applyCamera() else placePointer() }
    }

    /** Sliding across the picture moves the cursor across the PC screen, times the speed setting. */
    private fun updateSpeed(shownWidth: Int = video.width) {
        if (shownWidth > 0) gestures.speed = videoW / shownWidth.toFloat() * store.pointerSpeed
    }

    override fun zoom(factor: Float, focusX: Float, focusY: Float, panX: Float, panY: Float) {
        val newZoom = (zoom * factor).coerceIn(1f, 5f)
        if (!touchMode && video.width > 0) {
            if (newZoom <= 1.01f) { resetZoom(); return }
            if (!following) {
                // Zooming in starts at the PC's pointer when the PC tells the phone where it is.
                // An older PC doesn't, so the pointer goes to the spot between the fingers.
                if (pcCursorKnown) {
                    cursorX = pcX; cursorY = pcY
                } else {
                    cursorX = ((focusX - video.left - video.translationX) / (zoom * video.width)).coerceIn(0f, 1f)
                    cursorY = ((focusY - video.top - video.translationY) / (zoom * video.height)).coerceIn(0f, 1f)
                }
                following = true
            }
            zoom = newZoom
            applyCamera()
            // Two fingers sliding move the picture, and the cursor in the middle goes with it.
            moveCursor(-panX / (zoom * video.width), -panY / (zoom * video.height))
            return
        }
        val localX = (focusX - video.left - video.translationX) / zoom
        val localY = (focusY - video.top - video.translationY) / zoom
        var tx = focusX - video.left - newZoom * localX + panX
        var ty = focusY - video.top - newZoom * localY + panY
        tx = tx.coerceIn(video.width * (1 - newZoom), 0f)
        ty = ty.coerceIn(video.height * (1 - newZoom), 0f)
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
        pcCursorKnown = true
        pcX = c.x.coerceIn(0f, 1f); pcY = c.y.coerceIn(0f, 1f); pcVisible = c.visible
        // The PC's word only counts once the finger has rested, so it never fights the finger
        // (its reports run a little behind). Then a mouse moved at the PC moves the view too.
        if (following && android.os.SystemClock.uptimeMillis() - lastLocalMove > 300) {
            cursorX = pcX; cursorY = pcY
            applyCamera()
        } else placePointer()
    }

    /** Centres the picture on the cursor. */
    private fun applyCamera() {
        val tx = root.width / 2f - video.left - zoom * cursorX * video.width
        val ty = root.height / 2f - video.top - zoom * cursorY * video.height
        video.scaleX = zoom; video.scaleY = zoom
        video.translationX = tx.coerceIn(video.width * (1 - zoom), 0f)
        video.translationY = ty.coerceIn(video.height * (1 - zoom), 0f)
        placePointer()
    }

    /** Draws the PC's pointer where it is in the picture as it is shown now. */
    private fun placePointer() {
        if (!pointer.hasShape || video.width == 0 || pointerScreenW <= 0) return
        val x = if (following) cursorX else pcX
        val y = if (following) cursorY else pcY
        val sx = video.left + video.translationX + zoom * x * video.width
        val sy = video.top + video.translationY + zoom * y * video.height
        val scale = zoom * video.width / pointerScreenW.toFloat()
        pointer.place(sx, sy, scale, pcVisible && (pcCursorKnown || following) && phase == Phase.Live)
    }

    private fun resetZoom() {
        following = false
        zoom = 1f
        video.scaleX = 1f; video.scaleY = 1f
        video.translationX = 0f; video.translationY = 0f
        placePointer()
    }

    override fun isZoomed() = zoom > 1.01f

    // -------------------------------------------------------------- input --

    override fun move(dx: Float, dy: Float) {
        // dx/dy are PC pixels of the video picture; tracked positions are 0–1 across it.
        if (following) moveCursor(dx / zoom / videoW, dy / zoom / videoH)
        else if (session != 0L) Core.pointerMove(session, dx / zoom, dy / zoom)
    }

    override fun moveTo(viewX: Float, viewY: Float) {
        if (session == 0L || video.width == 0) return
        val x = (viewX - video.left - video.translationX) / (zoom * video.width)
        val y = (viewY - video.top - video.translationY) / (zoom * video.height)
        Core.pointerTo(session, x.coerceIn(0f, 1f), y.coerceIn(0f, 1f))
        // Show the pointer there at once; the PC's own report follows.
        if (pcCursorKnown) { pcX = x.coerceIn(0f, 1f); pcY = y.coerceIn(0f, 1f); placePointer() }
    }

    override fun button(code: Int, pressed: Boolean) {
        if (pressed) DevLog.i("touch", "click button=$code mode=${if (touchMode) "touch" else "trackpad"}")
        if (session != 0L) Core.button(session, code, pressed)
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
        Core.text(session, text)
    }

    override fun key(code: Int) {
        if (session != 0L) tap(code)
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

    /** Back closes what's open first, then the session. */
    private fun back() {
        when {
            showQuality -> { showQuality = false; updateLayers() }
            showHelp -> { showHelp = false; store.gestureHelpSeen = true; updateLayers() }
            shortcutMenu || screenMenu -> { shortcutMenu = false; screenMenu = false }
            panelOpen -> { panelOpen = false; shortcutMenu = false; screenMenu = false }
            keysVisible -> { keysVisible = false; keyInput.hide(); updateLayers() }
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

    private fun deviceName(): String =
        android.provider.Settings.Global.getString(contentResolver, android.provider.Settings.Global.DEVICE_NAME)
            ?: "${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}"

    // ------------------------------------------------------------ compose --

    private val glass = Color(0xE61C1C22)

    @Composable
    private fun EdgeHandleAndPanel() {
        if (phase != Phase.Live) return
        var containerHeightPx by remember { mutableFloatStateOf(0f) }
        val handleHeightPx = with(LocalDensity.current) { 44.dp.toPx() }
        var handleYPx by remember { mutableFloatStateOf(0f) }
        LaunchedEffect(containerHeightPx) {
            if (containerHeightPx > 0f) {
                val maxY = (containerHeightPx - handleHeightPx).coerceAtLeast(0f)
                handleYPx = (handleYFraction * maxY).coerceIn(0f, maxY)
            }
        }
        Box(Modifier.fillMaxSize().onSizeChanged { containerHeightPx = it.height.toFloat() }) {
            AnimatedVisibility(panelOpen, enter = fadeIn(), exit = fadeOut()) {
                Box(
                    Modifier.fillMaxSize().background(Color(0x73000000)).clickable {
                        panelOpen = false; shortcutMenu = false; screenMenu = false
                    },
                )
            }
            AnimatedVisibility(
                visible = panelOpen,
                enter = slideInHorizontally(initialOffsetX = { it }),
                exit = slideOutHorizontally(targetOffsetX = { it }),
                modifier = Modifier.align(Alignment.CenterEnd),
            ) { ControlPanel() }
            if (!panelOpen && containerHeightPx > 0f) {
                Box(
                    Modifier
                        .align(Alignment.TopEnd)
                        .offset { IntOffset(0, handleYPx.roundToInt()) }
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
                                        if (containerHeightPx > handleHeightPx)
                                            handleYPx = (handleYPx + dy).coerceIn(0f, containerHeightPx - handleHeightPx)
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
            transfers.values.minByOrNull { it.id }?.let {
                Box(Modifier.align(Alignment.TopCenter).padding(top = 12.dp)) { TransferPill(it, transfers.size - 1) }
            }
        }
    }

    @Composable
    private fun ControlPanel() {
        Column(
            Modifier.fillMaxHeight().fillMaxWidth(0.70f).background(glass)
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(
                Modifier.weight(1f).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                // Header
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("CONTROLS", color = Color(0xFFAAAAAA), fontSize = 11.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.5.sp)
                    if (store.showLatency) LatencyChip()
                    IconButton(onClick = { panelOpen = false; shortcutMenu = false; screenMenu = false }) {
                        Icon(Icons.Default.Close, "Close", tint = Color.White)
                    }
                }
                // Primary grid: Keyboard, Mode, Copy, Paste
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        PanelButton(Icons.Default.Keyboard, "Keyboard", keysVisible, Modifier.weight(1f)) {
                            keysVisible = !keysVisible
                            DevLog.i("panel", "Keyboard visible=$keysVisible")
                            if (keysVisible) panelOpen = false
                            if (keysVisible) keyInput.show() else keyInput.hide()
                            updateLayers()
                        }
                        PanelButton(
                            if (touchMode) Icons.Default.TouchApp else Icons.Default.Mouse,
                            if (touchMode) "Touch" else "Trackpad",
                            false,
                            Modifier.weight(1f),
                        ) {
                            touchMode = !touchMode
                            DevLog.i("panel", "mode switch touch=$touchMode")
                            gestures.touchMode = touchMode
                            following = false
                            placePointer()
                            store.touchMode = touchMode
                        }
                    }
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        PanelButton(Icons.Default.ContentCopy, "Copy", false, Modifier.weight(1f), tint = GoodGreen) { DevLog.i("panel", "Copy"); panelOpen = false; copyClipboard() }
                        PanelButton(Icons.Default.ContentPaste, "Paste", false, Modifier.weight(1f), tint = GoodGreen) { DevLog.i("panel", "Paste"); panelOpen = false; pasteClipboard() }
                    }
                }
                // Secondary row
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SmallPanelButton(Icons.Default.UploadFile, "Send File", Modifier.weight(1f)) { DevLog.i("panel", "Send File"); panelOpen = false; sendFiles() }
                    Box(Modifier.weight(1f)) {
                        SmallPanelButton(Icons.Default.Bolt, "Shortcuts", Modifier.fillMaxWidth(), enabled = shortcuts.isNotEmpty()) { shortcutMenu = true }
                        DropdownMenu(expanded = shortcutMenu, onDismissRequest = { shortcutMenu = false }) {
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
                    }
                    Box(Modifier.weight(1f)) {
                        SmallPanelButton(Icons.Default.Monitor, "Screen", Modifier.fillMaxWidth(), enabled = screens.size >= 2) { screenMenu = true }
                        DropdownMenu(expanded = screenMenu, onDismissRequest = { screenMenu = false }) {
                            screens.forEachIndexed { i, sc ->
                                DropdownMenuItem(
                                    text = {
                                        Column {
                                            Text("Screen ${i + 1} — ${sc.width}×${sc.height}")
                                            if (sc.name.isNotBlank()) Text(sc.name, style = MaterialTheme.typography.bodySmall)
                                        }
                                    },
                                    leadingIcon = {
                                        if (i == currentScreen) Icon(Icons.Default.Check, "Showing") else Spacer(Modifier.size(24.dp))
                                    },
                                    onClick = {
                                        screenMenu = false
                                        if (session != 0L && i != currentScreen) {
                                            DevLog.i("panel", "Screen $i"); currentScreen = i; resetZoom(); Core.chooseScreen(session, i)
                                        }
                                    },
                                )
                            }
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SmallPanelButton(Icons.Default.FitScreen, "Fit", Modifier.weight(1f)) { DevLog.i("panel", "Fit"); resetZoom() }
                    SmallPanelButton(Icons.Default.HighQuality, "Quality", Modifier.weight(1f)) { DevLog.i("panel", "Quality opened"); panelOpen = false; showQuality = true; updateLayers() }
                    SmallPanelButton(Icons.AutoMirrored.Filled.HelpOutline, "Help", Modifier.weight(1f)) { DevLog.i("panel", "Help"); panelOpen = false; showHelp = true; updateLayers() }
                }
            }
            Button(
                onClick = { DevLog.i("panel", "End Session"); finish() },
                modifier = Modifier.fillMaxWidth(),
                colors = ButtonDefaults.buttonColors(containerColor = Color(0xFFB71C1C), contentColor = Color.White),
            ) {
                Icon(Icons.Default.PowerSettingsNew, null)
                Spacer(Modifier.width(8.dp))
                Text("End Session")
            }
        }
    }

    @Composable
    private fun PanelButton(
        icon: ImageVector,
        label: String,
        active: Boolean,
        modifier: Modifier = Modifier,
        tint: Color = Color.White,
        onClick: () -> Unit,
    ) {
        Column(
            modifier.clip(RoundedCornerShape(12.dp))
                .background(if (active) MaterialTheme.colorScheme.primary.copy(alpha = 0.5f) else Color(0x33FFFFFF))
                .clickable(onClick = onClick)
                .padding(vertical = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Icon(icon, label, tint = tint, modifier = Modifier.size(24.dp))
            Spacer(Modifier.height(4.dp))
            Text(label, color = tint.copy(alpha = 0.9f), fontSize = 12.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.Center)
        }
    }

    @Composable
    private fun SmallPanelButton(
        icon: ImageVector,
        label: String,
        modifier: Modifier = Modifier,
        enabled: Boolean = true,
        onClick: () -> Unit,
    ) {
        val alpha = if (enabled) 1f else 0.38f
        Column(
            modifier.clip(RoundedCornerShape(10.dp))
                .background(Color(0x22FFFFFF))
                .clickable(enabled = enabled, onClick = onClick)
                .padding(horizontal = 6.dp, vertical = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(icon, label, tint = Color.White.copy(alpha = alpha), modifier = Modifier.size(20.dp))
            Spacer(Modifier.height(3.dp))
            Text(label, color = Color.White.copy(alpha = alpha * 0.85f), fontSize = 11.sp, textAlign = TextAlign.Center)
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

    @Composable
    private fun TransferPill(t: Event.Transfer, more: Int) {
        val pct = if (t.total > 0) (t.done * 100 / t.total).toInt() else 0
        Row(
            Modifier.padding(top = 6.dp).widthIn(max = 360.dp).clip(RoundedCornerShape(16.dp)).background(glass)
                .padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(if (t.incoming) Icons.Default.Download else Icons.Default.Upload, null, tint = Color.White, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text(
                "${t.name} · $pct%" + if (more > 0) " (+$more)" else "",
                color = Color.White, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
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
        Row(
            Modifier.fillMaxWidth().background(glass).horizontalScroll(rememberScrollState()).padding(6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            KeyChip("Copy") { copyClipboard() }
            KeyChip("Paste") { pasteClipboard() }
            KeyChip("Esc") { key(Keys.ESC) }
            KeyChip("Tab") { key(Keys.TAB) }
            KeyChip("Ctrl", ctrl) { ctrl = !ctrl }
            KeyChip("Alt", alt) { alt = !alt }
            KeyChip("Super", meta) { meta = !meta }
            KeyChip("←") { key(Keys.LEFT) }
            KeyChip("↑") { key(Keys.UP) }
            KeyChip("↓") { key(Keys.DOWN) }
            KeyChip("→") { key(Keys.RIGHT) }
            KeyChip("Home") { key(Keys.HOME) }
            KeyChip("End") { key(Keys.END) }
            KeyChip("PgUp") { key(Keys.PAGEUP) }
            KeyChip("PgDn") { key(Keys.PAGEDOWN) }
            KeyChip("Del") { key(Keys.DELETE) }
            Keys.F.forEachIndexed { i, code -> KeyChip("F${i + 1}") { key(code) } }
        }
    }

    @Composable
    private fun KeyChip(label: String, on: Boolean = false, onClick: () -> Unit) {
        Box(
            Modifier.clip(RoundedCornerShape(10.dp))
                .background(if (on) MaterialTheme.colorScheme.primary else Color(0x33FFFFFF))
                .clickable(onClick = onClick)
                .padding(horizontal = 14.dp, vertical = 10.dp),
        ) {
            Text(label, color = Color.White, fontWeight = FontWeight.Medium)
        }
    }

    @Composable
    private fun Overlay() {
        Box(Modifier.fillMaxSize().background(if (phase == Phase.Live) Color(0x99000000) else Color(0xFF101114))) {
            when {
                phase == Phase.Connecting -> Center {
                    CircularProgressIndicator(color = Color.White)
                    Spacer(Modifier.height(20.dp))
                    Text(message, color = Color.White, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
                    Spacer(Modifier.height(24.dp))
                    TextButton(onClick = { finish() }) { Text("Cancel") }
                }
                phase == Phase.Ended -> Center {
                    Icon(Icons.Default.DesktopAccessDisabled, null, tint = Color.White, modifier = Modifier.size(56.dp))
                    Spacer(Modifier.height(16.dp))
                    Text("Disconnected from $pcName", color = Color.White, style = MaterialTheme.typography.titleLarge)
                    Spacer(Modifier.height(8.dp))
                    Text(message, color = Color(0xFFCCCCCC), textAlign = TextAlign.Center, modifier = Modifier.widthIn(max = 520.dp))
                    Spacer(Modifier.height(24.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Button(onClick = { DevLog.i("session", "reconnect attempt (Try again)"); connect() }) { Text("Try again") }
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
                            }) {
                                Icon(Icons.Default.PowerSettingsNew, null)
                                Spacer(Modifier.width(8.dp))
                                Text("Wake PC")
                            }
                        }
                        OutlinedButton(onClick = { finish() }) { Text("Back", color = Color.White) }
                    }
                }
                showQuality -> QualityPicker()
                showHelp -> GestureHelp()
            }
        }
    }

    @Composable
    private fun Center(content: @Composable ColumnScope.() -> Unit) {
        Column(
            Modifier.fillMaxSize().padding(24.dp),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
            content = content,
        )
    }

    @Composable
    private fun QualityPicker() {
        val options = listOf(
            Triple("Best", 25000, 60), Triple("Balanced", 12000, 60),
            Triple("Mobile data", 4000, 30), Triple("Weak signal", 1500, 30),
        )
        Box(Modifier.fillMaxSize().clickable { showQuality = false; updateLayers() }, contentAlignment = Alignment.Center) {
            Card(Modifier.widthIn(max = 420.dp).padding(24.dp).clickable(enabled = false) {}) {
                Column(Modifier.padding(20.dp)) {
                    Text("Picture quality", style = MaterialTheme.typography.titleLarge)
                    Spacer(Modifier.height(8.dp))
                    options.forEach { (label, kbps, fps) ->
                        Row(
                            Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable {
                                store.kbps = kbps; store.fps = fps
                                DevLog.i("panel", "Quality choice $label kbps=$kbps fps=$fps")
                                if (session != 0L) Core.setQuality(session, kbps, fps)
                                showQuality = false; updateLayers()
                            }.padding(vertical = 10.dp, horizontal = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            RadioButton(store.kbps == kbps, null)
                            Spacer(Modifier.width(8.dp))
                            Column {
                                Text(label, style = MaterialTheme.typography.titleMedium)
                                Text("${kbps / 1000f} Mbit/s · $fps fps".replace(".0 ", " "), style = MaterialTheme.typography.bodySmall)
                            }
                        }
                    }
                }
            }
        }
    }

    @Composable
    private fun GestureHelp() {
        val close = { showHelp = false; store.gestureHelpSeen = true; updateLayers() }
        Box(Modifier.fillMaxSize().clickable { close() }, contentAlignment = Alignment.Center) {
            Card(Modifier.widthIn(max = 640.dp).padding(24.dp).clickable(enabled = false) {}) {
                Column(Modifier.padding(20.dp)) {
                    Text("Controls", style = MaterialTheme.typography.titleLarge)
                    Spacer(Modifier.height(8.dp))
                    // Shrinks to fit short screens and large text, so "Got it" always shows.
                    Column(Modifier.weight(1f, fill = false).heightIn(max = 260.dp).verticalScrollCompat()) {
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

@Composable
private fun Modifier.verticalScrollCompat(): Modifier = this.then(Modifier.verticalScroll(rememberScrollState()))
