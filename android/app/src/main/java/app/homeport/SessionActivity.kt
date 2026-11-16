package app.homeport

import android.app.AlertDialog
import android.graphics.Color
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlin.concurrent.thread
import kotlin.math.max
import kotlin.math.min

/** The remote-control screen: the PC's picture, touch controls and a toolbar. */
class SessionActivity : AppCompatActivity(), Gestures.Output, KeyInput.Sink {
    private lateinit var store: Store
    private lateinit var root: FrameLayout
    private lateinit var video: SurfaceView
    private lateinit var status: TextView
    private lateinit var toolbar: LinearLayout
    private lateinit var keysBar: HorizontalScrollView
    private lateinit var latency: TextView
    private lateinit var modeButton: TextView
    private lateinit var keyInput: KeyInput
    private lateinit var gestures: Gestures

    @Volatile private var session = 0L
    @Volatile private var running = true
    private var decoder: Decoder? = null
    /** All decoder calls hold this: the session thread decodes, the UI thread creates and frees. */
    private val decLock = Any()
    private var pendingFormat: Event.VideoFormat? = null
    private var videoW = 1920
    private var videoH = 1080
    private var zoom = 1f
    private val ui = Handler(Looper.getMainLooper())
    private val longPress = Runnable { gestures.onLongPress() }

    // Sticky modifiers from the keys bar (apply to the next key, then release).
    private var ctrl = false
    private var alt = false
    private var meta = false
    private val modViews = mutableMapOf<String, TextView>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = Store(this)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }

        gestures = Gestures(this, this).apply { touchMode = store.touchMode }
        root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        video = SurfaceView(this)
        root.addView(video, FrameLayout.LayoutParams(-1, -1, Gravity.CENTER))
        keyInput = KeyInput(this, this)
        root.addView(keyInput, FrameLayout.LayoutParams(1, 1))
        status = TextView(this).apply {
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            gravity = Gravity.CENTER
            setPadding(dp(24), 0, dp(24), 0)
            text = "Connecting to ${intent.getStringExtra("name")}…"
        }
        root.addView(status, FrameLayout.LayoutParams(-1, -1))
        buildToolbar()
        buildKeysBar()
        root.setOnTouchListener { _, e -> gestures.onTouch(e) }
        setContentView(root)

        video.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(h: SurfaceHolder) {
                synchronized(decLock) { decoder = Decoder(h.surface) }
                pendingFormat?.let { applyFormat(it) }
            }
            override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, hh: Int) {}
            override fun surfaceDestroyed(h: SurfaceHolder) {
                synchronized(decLock) { decoder?.release(); decoder = null }
            }
        })
        root.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> fitVideo() }
        connect()
    }

    // ------------------------------------------------------------- network --

    private fun connect() {
        val id = intent.getStringExtra("id") ?: return finish()
        val dm = resources.displayMetrics
        val maxW = max(dm.widthPixels, dm.heightPixels)
        val maxH = min(dm.widthPixels, dm.heightPixels)
        thread(name = "homeport-session") {
            try {
                val h = Core.client(store)
                session = Core.connect(h, id, deviceName(), maxW, maxH, store.kbps, store.fps, Decoder.hasHardwareHevc())
            } catch (e: Exception) {
                runOnUiThread { showError("Couldn't connect: ${e.message}") }
                return@thread
            }
            val s = session
            while (running) {
                val bytes = Core.nextEvent(s, 50)
                if (bytes == null) {
                    synchronized(decLock) { decoder?.drain() }
                    continue
                }
                when (val ev = Event.parse(bytes)) {
                    is Event.Frame -> synchronized(decLock) { decoder?.decode(ev.data, ev.offset, ev.ptsUs, ev.keyframe) }
                    is Event.VideoFormat -> runOnUiThread { applyFormat(ev) }
                    is Event.Connected -> runOnUiThread { status.text = "Waiting for the picture from ${ev.hostName}…" }
                    is Event.Latency -> runOnUiThread { latency.text = "${ev.rttMs} ms" }
                    is Event.Notice -> runOnUiThread { status.text = ev.text }
                    is Event.Closed -> {
                        runOnUiThread { showError(ev.reason) }
                        break
                    }
                    null -> {}
                }
            }
        }
    }

    private fun applyFormat(f: Event.VideoFormat) {
        videoW = f.width; videoH = f.height
        fitVideo()
        synchronized(decLock) {
            val d = decoder
            if (d == null) { pendingFormat = f; return }
            pendingFormat = null
            d.configure(f.hevc, f.width, f.height, f.fps)
        }
        status.visibility = View.GONE
        updateSpeed()
    }

    private fun showError(text: String) {
        status.visibility = View.VISIBLE
        status.text = "$text\n\nTap to go back."
        status.setOnClickListener { finish() }
        root.setOnTouchListener(null)
    }

    override fun onStop() {
        super.onStop()
        // Leaving the app ends the session, so the PC is never left open.
        if (!isChangingConfigurations) finish()
    }

    override fun onDestroy() {
        running = false
        val s = session
        session = 0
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
    }

    /** Sliding across the picture moves the cursor across the PC screen (before acceleration). */
    private fun updateSpeed(shownWidth: Int = video.width) {
        if (shownWidth > 0) gestures.speed = videoW / shownWidth.toFloat()
    }

    override fun zoom(factor: Float, focusX: Float, focusY: Float, panX: Float, panY: Float) {
        val newZoom = (zoom * factor).coerceIn(1f, 5f)
        // Keep the point under the fingers in place, then follow the fingers.
        val localX = (focusX - video.left - video.translationX) / zoom
        val localY = (focusY - video.top - video.translationY) / zoom
        var tx = focusX - video.left - newZoom * localX + panX
        var ty = focusY - video.top - newZoom * localY + panY
        tx = tx.coerceIn(video.width * (1 - newZoom), 0f)
        ty = ty.coerceIn(video.height * (1 - newZoom), 0f)
        zoom = newZoom
        video.scaleX = zoom; video.scaleY = zoom
        video.translationX = tx; video.translationY = ty
    }

    override fun isZoomed() = zoom > 1.01f

    // -------------------------------------------------------------- input --

    override fun move(dx: Float, dy: Float) {
        if (session != 0L) Core.pointerMove(session, dx / zoom, dy / zoom)
    }

    override fun moveTo(viewX: Float, viewY: Float) {
        if (session == 0L || video.width == 0) return
        val x = (viewX - video.left - video.translationX) / (zoom * video.width)
        val y = (viewY - video.top - video.translationY) / (zoom * video.height)
        Core.pointerTo(session, x.coerceIn(0f, 1f), y.coerceIn(0f, 1f))
    }

    override fun button(code: Int, pressed: Boolean) {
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
            val c = text.firstOrNull()
            val code = c?.let { Keys.forChar(it) }
            if (code != null) { tap(code); return }
        }
        Core.text(session, text)
    }

    override fun key(code: Int) {
        if (session != 0L) tap(code)
    }

    /** Presses and releases a key, holding any sticky modifiers. */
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
        if (mods.isNotEmpty()) {
            ctrl = false; alt = false; meta = false
            updateMods()
        }
    }

    /** A hardware keyboard on the phone sends real key codes straight through. */
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.keyCode == KeyEvent.KEYCODE_BACK) {
            if (event.action == KeyEvent.ACTION_UP) toggleToolbar()
            return true
        }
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

    // ------------------------------------------------------------ toolbar --

    private fun buildToolbar() {
        toolbar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setBackgroundColor(Color.argb(170, 20, 20, 24))
            setPadding(dp(6), dp(4), dp(6), dp(4))
            gravity = Gravity.CENTER_VERTICAL
        }
        fun add(label: String, onClick: (TextView) -> Unit) = chip(label, onClick).also { toolbar.addView(it) }
        add("⌨ Keyboard") { keyInput.show(); keysBar.visibility = View.VISIBLE }
        modeButton = add(modeLabel()) {
            gestures.touchMode = !gestures.touchMode
            store.touchMode = gestures.touchMode
            it.text = modeLabel()
        }
        add("Keys") { keysBar.visibility = if (keysBar.visibility == View.VISIBLE) View.GONE else View.VISIBLE }
        add("Quality") { chooseQuality() }
        add("Fit") { zoom = 1f; video.scaleX = 1f; video.scaleY = 1f; video.translationX = 0f; video.translationY = 0f }
        add("✕ End") { finish() }
        latency = TextView(this).apply { setTextColor(Color.LTGRAY); setPadding(dp(10), 0, dp(6), 0) }
        toolbar.addView(latency)
        val scroller = HorizontalScrollView(this).apply { addView(toolbar); isHorizontalScrollBarEnabled = false }
        root.addView(scroller, FrameLayout.LayoutParams(-2, -2, Gravity.TOP or Gravity.CENTER_HORIZONTAL))
    }

    private fun toggleToolbar() {
        val bar = toolbar.parent as View
        bar.visibility = if (bar.visibility == View.VISIBLE) View.GONE else View.VISIBLE
    }

    private fun modeLabel() = if (gestures.touchMode) "☝ Touch mode" else "▭ Trackpad mode"

    private fun buildKeysBar() {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setBackgroundColor(Color.argb(200, 20, 20, 24))
            setPadding(dp(4), dp(4), dp(4), dp(4))
        }
        fun k(label: String, code: Int) = row.addView(chip(label) { key(code) })
        fun mod(label: String, set: () -> Unit) = row.addView(chip(label) { set(); updateMods() }.also { modViews[label] = it })
        k("Esc", Keys.ESC); k("Tab", Keys.TAB)
        mod("Ctrl") { ctrl = !ctrl }; mod("Alt") { alt = !alt }; mod("Super") { meta = !meta }
        k("←", Keys.LEFT); k("↑", Keys.UP); k("↓", Keys.DOWN); k("→", Keys.RIGHT)
        k("Home", Keys.HOME); k("End", Keys.END); k("PgUp", Keys.PAGEUP); k("PgDn", Keys.PAGEDOWN)
        k("Del", Keys.DELETE)
        Keys.F.forEachIndexed { i, code -> k("F${i + 1}", code) }
        keysBar = HorizontalScrollView(this).apply { addView(row); visibility = View.GONE }
        root.addView(keysBar, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM))
        // Sit just above the phone keyboard when it is open.
        root.setOnApplyWindowInsetsListener { _, insets ->
            val ime = WindowInsetsCompat.toWindowInsetsCompat(insets).getInsets(WindowInsetsCompat.Type.ime()).bottom
            (keysBar.layoutParams as FrameLayout.LayoutParams).bottomMargin = ime
            keysBar.requestLayout()
            insets
        }
    }

    private fun updateMods() {
        val on = mapOf("Ctrl" to ctrl, "Alt" to alt, "Super" to meta)
        modViews.forEach { (k, v) -> v.setBackgroundColor(if (on[k] == true) Color.rgb(47, 111, 237) else Color.argb(90, 255, 255, 255)) }
    }

    private fun chooseQuality() {
        val options = arrayOf(
            "Best — 25 Mbit/s, 60 fps" to (25000 to 60),
            "Balanced — 12 Mbit/s, 60 fps" to (12000 to 60),
            "Mobile data — 4 Mbit/s, 30 fps" to (4000 to 30),
            "Weak signal — 1.5 Mbit/s, 30 fps" to (1500 to 30),
        )
        AlertDialog.Builder(this)
            .setTitle("Picture quality")
            .setItems(options.map { it.first }.toTypedArray()) { _, i ->
                val (kbps, fps) = options[i].second
                store.kbps = kbps; store.fps = fps
                if (session != 0L) Core.setQuality(session, kbps, fps)
            }
            .show()
    }

    private fun chip(label: String, onClick: (TextView) -> Unit) = TextView(this).apply {
        text = label
        setTextColor(Color.WHITE)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        setPadding(dp(12), dp(8), dp(12), dp(8))
        setBackgroundColor(Color.argb(90, 255, 255, 255))
        val lp = LinearLayout.LayoutParams(-2, -2)
        lp.marginEnd = dp(6)
        layoutParams = lp
        setOnClickListener { onClick(this) }
    }

    private fun deviceName(): String =
        android.provider.Settings.Global.getString(contentResolver, android.provider.Settings.Global.DEVICE_NAME)
            ?: "${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}"

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()
}
