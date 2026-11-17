package app.homeport.wakehelper

import android.annotation.SuppressLint
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.text.format.DateFormat
import android.text.format.DateUtils
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.painter.BitmapPainter
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import app.homeport.update.InstallReceiver
import app.homeport.update.Updates
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the helper reports (parsed from WakeCore.snapshot). */
private data class Snapshot(
    val name: String = "",
    val online: Boolean = false,
    val pairingSecsLeft: Long = 0,
    val phones: List<Phone> = listOf(),
    val pcs: List<Pc> = listOf(),
    val wakes: Int = 0,
    val log: List<Pair<Long, String>> = listOf(),
) {
    data class Phone(val id: String, val name: String, val pairedAt: Long)
    data class Pc(val name: String, val lastWoken: Long)

    companion object {
        fun parse(s: String): Snapshot {
            var snap = Snapshot()
            val phones = mutableListOf<Phone>()
            val pcs = mutableListOf<Pc>()
            val log = mutableListOf<Pair<Long, String>>()
            for (line in s.lines()) {
                val f = line.split('\t')
                when (f[0]) {
                    "N" -> snap = snap.copy(name = f.getOrElse(1) { "" })
                    "O" -> snap = snap.copy(online = f.getOrNull(1) == "1")
                    "F" -> snap = snap.copy(pairingSecsLeft = f.getOrNull(1)?.toLongOrNull() ?: 0)
                    "W" -> snap = snap.copy(wakes = f.getOrNull(1)?.toIntOrNull() ?: 0)
                    "P" -> if (f.size >= 4) phones += Phone(f[1], f[2], f[3].toLongOrNull() ?: 0)
                    "C" -> if (f.size >= 4) pcs += Pc(f[1], f[3].toLongOrNull() ?: 0)
                    "L" -> if (f.size >= 3) log += (f[1].toLongOrNull() ?: 0) to f[2]
                }
            }
            return snap.copy(phones = phones, pcs = pcs, log = log)
        }
    }
}

private val Bg = Color(0xFF121318)
private val Card = Color(0xFF1E1F25)
private val Text1 = Color(0xFFE3E2E9)
private val Text2 = Color(0xFFC4C6D0)
private val Accent = Color(0xFFB2C5FF)
private val Good = Color(0xFF4CC77F)
private val Bad = Color(0xFFFFB4AB)

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        HelperService.start(this, "opened")
        askToRunFreely()
        setContent {
            MaterialTheme(
                colorScheme = darkColorScheme(
                    primary = Accent, onPrimary = Color(0xFF002C71), background = Bg, surface = Card,
                    onSurface = Text1, onBackground = Text1, error = Bad,
                ),
            ) {
                Surface(Modifier.fillMaxSize(), color = Bg) { Screen() }
            }
        }
    }

    /** Goes up each time the screen comes back (e.g. from Android's install confirmation). */
    private var resumes by mutableIntStateOf(0)

    override fun onResume() {
        super.onResume()
        InstallReceiver.inFront = true
        resumes++
    }

    override fun onPause() {
        super.onPause()
        InstallReceiver.inFront = false
    }

    /** An update downloaded in the background that Android wants someone to confirm: (version, file). */
    private fun waitingUpdate(): Pair<String, java.io.File>? {
        val prefs = HelperService.updatePrefs(this)
        val v = prefs.getString("waitingVersion", null) ?: return null
        val f = java.io.File(prefs.getString("waitingFile", null) ?: return null)
        return if (Updates.isNewer(v, BuildConfig.VERSION_NAME) && f.isFile) v to f else null
    }

    @Composable
    private fun Screen() {
        var snap by remember { mutableStateOf<Snapshot?>(null) }
        var pairCode by remember { mutableStateOf<String?>(null) }
        var removing by remember { mutableStateOf<Snapshot.Phone?>(null) }
        var showTips by remember { mutableStateOf(false) }
        var message by remember { mutableStateOf<String?>(null) }
        var update by remember { mutableStateOf(waitingUpdate()) }
        val scope = rememberCoroutineScope()
        // Back from Android's install screen without installing: the update is still offered.
        LaunchedEffect(resumes) { if (message?.startsWith("Installing update") == true) message = null }
        val firstFocus = remember { FocusRequester() }

        // Follow the helper: read again whenever something changed, and every few
        // seconds anyway (the pairing code's minutes left).
        var startError by remember { mutableStateOf<String?>(null) }
        LaunchedEffect(Unit) {
            var seen = -1L
            var lastRead = 0L
            var phonesBefore = -1
            var missingSince = 0L
            while (true) {
                val now = System.currentTimeMillis()
                val text = HelperService.use { h ->
                    val c = WakeCore.changes(h)
                    if (c != seen || now - lastRead > 5_000) {
                        seen = c
                        lastRead = now
                        WakeCore.snapshot(h)
                    } else ""
                }
                if (text == null) {
                    // Not running (yet): show why, and start it again if it stays away.
                    startError = HelperService.startError
                    if (missingSince == 0L) missingSince = now
                    if (now - missingSince > 15_000) {
                        HelperService.start(this@MainActivity, "opened")
                        missingSince = now
                    }
                } else if (text.isNotEmpty()) {
                    missingSince = 0L
                    startError = null
                    val s = Snapshot.parse(text)
                    // A phone just paired: close the code.
                    if (pairCode != null && phonesBefore >= 0 && s.phones.size > phonesBefore) {
                        pairCode = null
                        message = "${s.phones.last().name} is paired. It can now wake your PCs through this TV."
                    }
                    if (pairCode != null && s.pairingSecsLeft == 0L) pairCode = null
                    phonesBefore = s.phones.size
                    snap = s
                }
                update = waitingUpdate()
                delay(500)
            }
        }
        LaunchedEffect(snap != null) { if (snap != null) runCatching { firstFocus.requestFocus() } }

        val s = snap
        Column(Modifier.fillMaxSize().padding(horizontal = 56.dp, vertical = 40.dp), verticalArrangement = Arrangement.spacedBy(28.dp)) {
            Header(s)
            if (s == null) {
                Text(
                    startError?.let { "The helper couldn't start: $it. It keeps trying." } ?: "Starting…",
                    color = Text2, fontSize = 20.sp,
                )
                return@Column
            }
            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(28.dp)) {
                // Scrolls (the remote's arrows move through it) when there are many PCs or phones.
                Panel(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                    PanelTitle("PCs it can wake")
                    if (s.pcs.isEmpty()) {
                        Hint("None yet. A PC appears here the first time a phone asks to wake it.")
                    }
                    s.pcs.forEach { pc ->
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                            Icon(Icons.Default.DesktopWindows, null, tint = Text1, modifier = Modifier.size(30.dp))
                            Column(Modifier.weight(1f)) {
                                Text(pc.name, color = Text1, fontSize = 20.sp, maxLines = 1)
                                Text("Woken ${ago(pc.lastWoken)}", color = Text2, fontSize = 15.sp, maxLines = 1)
                            }
                            TvButton("Wake now", primary = false, onClick = {
                                scope.launch {
                                    message = withContext(Dispatchers.IO) {
                                        try {
                                            HelperService.use { WakeCore.wakeNow(it, pc.name) }
                                                ?: throw IllegalStateException("the helper isn't running")
                                            "Sent the wake signal to ${pc.name}."
                                        } catch (e: Exception) {
                                            "Couldn't wake ${pc.name}: ${e.message}"
                                        }
                                    }
                                }
                            })
                        }
                    }
                    Spacer(Modifier.height(8.dp))
                    PanelTitle("Phones allowed to ask")
                    if (s.phones.isEmpty()) Hint("None yet. Choose \"Pair a phone\" below.")
                    s.phones.forEach { p ->
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                            Icon(Icons.Default.PhoneAndroid, null, tint = Text1, modifier = Modifier.size(30.dp))
                            Text(p.name, color = Text1, fontSize = 20.sp, maxLines = 1, modifier = Modifier.weight(1f))
                            TvButton("Remove", { removing = p }, primary = false)
                        }
                    }
                }
                Panel(Modifier.weight(1f)) {
                    PanelTitle("Recent")
                    val recent = s.log.takeLast(40).reversed()
                    LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        items(recent) { (t, text) ->
                            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                                Text(time(t), color = Text2, fontSize = 15.sp, modifier = Modifier.width(110.dp))
                                Text(text, color = Text1, fontSize = 16.sp)
                            }
                        }
                    }
                }
            }
            message?.let { Text(it, color = Accent, fontSize = 18.sp) }
            Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                TvButton(
                    "Pair a phone",
                    {
                        message = null
                        pairCode = HelperService.use { WakeCore.pairingCode(it) }
                    },
                    Modifier.focusRequester(firstFocus),
                    big = true,
                )
                TvButton("Keep it working in standby", { showTips = true }, primary = false, big = true)
                update?.let { (v, file) ->
                    TvButton("Install update $v", {
                        message = "Installing update $v…"
                        scope.launch {
                            val err = withContext(Dispatchers.IO) {
                                runCatching { Updates.install(applicationContext, file, confirm = true) }.exceptionOrNull()
                            }
                            if (err != null) message = "Couldn't install update $v: ${err.message}"
                        }
                    }, primary = false, big = true)
                }
            }
        }

        pairCode?.let { code ->
            val qrText = code.substringBefore('\n')
            val short = code.substringAfter('\n', "").trim()
            PairDialog(qrText, short, s?.pairingSecsLeft ?: 0, onClose = {
                HelperService.use { WakeCore.cancelPairing(it) }
                pairCode = null
            })
        }
        removing?.let { p ->
            AlertDialog(
                onDismissRequest = { removing = null },
                title = { Text("Remove ${p.name}?") },
                text = { Text("It won't be able to wake PCs through this TV any more. To use it again, pair it again.") },
                confirmButton = { TvButton("Remove", { HelperService.use { WakeCore.removePhone(it, p.id) }; removing = null }) },
                dismissButton = { TvButton("Cancel", { removing = null }, primary = false) },
            )
        }
        if (showTips) {
            AlertDialog(
                onDismissRequest = { showTips = false },
                title = { Text("Keep it working in standby") },
                text = {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text("The helper runs in the background, also when the TV is off with the remote.")
                        Text("For that, the TV must stay on the network in standby. In the TV's Settings, under System → Power & energy (or similar), turn on \"Network standby\" (sometimes called \"Wake on network\" or \"Quick start\").")
                        Text("Unplugging the TV stops it. It starts again by itself when the TV starts.")
                        Text("If a phone can't reach it while the TV is off, the list under \"Recent\" shows what the TV did.")
                    }
                },
                confirmButton = { TvButton("OK", { showTips = false }) },
            )
        }
    }

    /**
     * Asks once to leave this app out of battery optimization, so Android lets it run and restart in the
     * background. (Not every TV has this screen; then nothing happens.)
     */
    @SuppressLint("BatteryLife")
    private fun askToRunFreely() {
        val pm = getSystemService(PowerManager::class.java) ?: return
        val prefs = getSharedPreferences("screen", MODE_PRIVATE)
        if (pm.isIgnoringBatteryOptimizations(packageName) || prefs.getBoolean("askedBattery", false)) return
        prefs.edit().putBoolean("askedBattery", true).apply()
        try {
            startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName")))
        } catch (_: Exception) {
        }
    }

    @Composable
    private fun Header(s: Snapshot?) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(20.dp)) {
            Box(
                Modifier.size(64.dp).clip(RoundedCornerShape(18.dp)).background(Color(0xFF1A4FC4)),
                contentAlignment = Alignment.Center,
            ) { Icon(Icons.Default.PowerSettingsNew, null, tint = Color(0xFFDCE6FF), modifier = Modifier.size(36.dp)) }
            Column {
                Text("Homeport Wake Helper", color = Text1, fontSize = 34.sp, fontWeight = FontWeight.Medium)
                val (dot, text) = when {
                    s == null -> Text2 to "Starting…"
                    !s.online -> Bad to "Not online yet. Check this TV's internet connection."
                    s.phones.isEmpty() -> Good to "Online. Pair a phone to start."
                    else -> Good to "Ready. Your phone can wake your PCs through this TV."
                }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.size(12.dp).clip(CircleShape).background(dot))
                    Text(text, color = Text2, fontSize = 19.sp)
                }
            }
        }
    }

    @Composable
    private fun Panel(modifier: Modifier, content: @Composable ColumnScope.() -> Unit) {
        Column(
            Modifier.fillMaxHeight().clip(RoundedCornerShape(24.dp)).background(Card).then(modifier).padding(28.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
            content = content,
        )
    }

    @Composable
    private fun PanelTitle(t: String) = Text(t, color = Accent, fontSize = 21.sp, fontWeight = FontWeight.Medium)

    @Composable
    private fun Hint(t: String) = Text(t, color = Text2, fontSize = 17.sp)

    @Composable
    private fun PairDialog(code: String, short: String, secsLeft: Long, onClose: () -> Unit) {
        val qr = remember(code) { qrBitmap(code, 600) }
        // Side by side, so it fits a TV screen (wide, not tall).
        Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Row(
                Modifier.widthIn(max = 880.dp).clip(RoundedCornerShape(28.dp)).background(Card).padding(32.dp),
                horizontalArrangement = Arrangement.spacedBy(32.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Image(BitmapPainter(qr.asImageBitmap()), "Pairing code", Modifier.size(280.dp).clip(RoundedCornerShape(12.dp)))
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text("Pair a phone", color = Text1, fontSize = 26.sp, fontWeight = FontWeight.Medium)
                    Text(
                        "On your phone, open Homeport → Settings → Waking your PC → Add a wake helper, and scan this code.",
                        color = Text2, fontSize = 17.sp,
                    )
                    if (short.isNotEmpty()) {
                        Text(
                            short, color = Text1, fontSize = 44.sp, fontWeight = FontWeight.Bold,
                            fontFamily = FontFamily.Monospace, letterSpacing = 3.sp,
                        )
                        Text(
                            "On a PC or handheld: Homeport → Remote PCs → Add a wake helper, then type this code.",
                            color = Text2, fontSize = 17.sp,
                        )
                    }
                    Text("The code works once, for ${(secsLeft + 59) / 60} more min.", color = Text2, fontSize = 15.sp)
                    // For typing it in on a phone whose camera can't read the QR code.
                    Text(code, color = Text2, fontSize = 10.sp, fontFamily = FontFamily.Monospace, lineHeight = 12.sp)
                    val focus = remember { FocusRequester() }
                    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
                    TvButton("Cancel", onClose, Modifier.focusRequester(focus), primary = false)
                }
            }
        }
    }

    /** A button that shows clearly when the remote has selected it (a white outline), as TVs need. */
    @Composable
    private fun TvButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, primary: Boolean = true, big: Boolean = false) {
        val source = remember { MutableInteractionSource() }
        val focused by source.collectIsFocusedAsState()
        val border = if (focused) BorderStroke(3.dp, Color.White) else if (primary) null else BorderStroke(1.dp, Text2)
        val pad = if (big) PaddingValues(horizontal = 32.dp, vertical = 14.dp) else ButtonDefaults.ContentPadding
        val size = if (big) 20.sp else 16.sp
        if (primary) {
            Button(onClick, modifier, border = border, interactionSource = source, contentPadding = pad) { Text(text, fontSize = size) }
        } else {
            OutlinedButton(
                onClick, modifier, border = border, interactionSource = source, contentPadding = pad,
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = if (focused) Color(0xFF2E3036) else Color.Transparent, contentColor = Text1,
                ),
            ) { Text(text, fontSize = size) }
        }
    }

    private fun ago(t: Long): String {
        if (t <= 0) return "never"
        val ms = t * 1000
        if (System.currentTimeMillis() - ms < 60_000) return "just now"
        return DateUtils.getRelativeTimeSpanString(ms).toString().replaceFirstChar { it.lowercase() }
    }

    private fun time(t: Long): String {
        val ms = t * 1000
        val clock = DateFormat.getTimeFormat(this).format(java.util.Date(ms))
        return if (DateUtils.isToday(ms)) clock else DateFormat.format("MMM d", ms).toString() + ", " + clock
    }
}

/** A QR code with a white border, black on white (what phone cameras read best). */
private fun qrBitmap(text: String, size: Int): Bitmap {
    val m = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, size, size, mapOf(EncodeHintType.MARGIN to 2))
    val px = IntArray(size * size) { i -> if (m.get(i % size, i / size)) 0xFF000000.toInt() else 0xFFFFFFFF.toInt() }
    return Bitmap.createBitmap(px, size, size, Bitmap.Config.ARGB_8888)
}
