package app.homeport

import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.platform.LocalConfiguration
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.withTimeoutOrNull
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.HelpOutline
import androidx.compose.material.icons.automirrored.filled.VolumeOff
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.homeport.ui.GoodGreen
import app.homeport.ui.HomeportTheme
import app.homeport.update.InstallReceiver
import app.homeport.update.Release
import app.homeport.update.Updates
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.concurrent.thread

/** How long the icon is held to wake a PC. */
private const val HOLD_MS = 3000

private enum class Screen { Home, AddPc, AddHelper, Settings, Help, Waking }

/** Where updating Homeport itself stands. */
private sealed interface Upd {
    data object None : Upd
    data class Ready(val r: Release) : Upd
    data class Downloading(val r: Release, val pct: Int) : Upd
    data class Installing(val r: Release) : Upd
    data class NeedPermission(val r: Release) : Upd
    data class Failed(val r: Release, val reason: String) : Upd
}

/** Updating Homeport itself, kept while the app runs (screens come and go). */
private object UpdateState {
    var upd by mutableStateOf<Upd>(Upd.None)
    /** The answer to "Check for updates" in Settings. */
    var checkMessage by mutableStateOf<String?>(null)
    var checking by mutableStateOf(false)
}

/** Look for an update at most this often when the app opens. */
private const val UPDATE_EVERY_MS = 6 * 60 * 60 * 1000L

class MainActivity : AppCompatActivity() {
    private lateinit var store: Store
    private var unlocked by mutableStateOf(false)
    private var scanned by mutableStateOf<String?>(null)
    /** A PC to wake (from holding its icon, or from a session that couldn't reach it). */
    private var waking by mutableStateOf<String?>(null)
    // Updating Homeport itself: kept for the whole app, so turning the phone doesn't lose a download.
    private var upd by UpdateState::upd
    private var checkMessage by UpdateState::checkMessage
    private var checking by UpdateState::checking
    private val onInstall: (Int, String?) -> Unit = { status, msg -> runOnUiThread { installResult(status, msg) } }

    private val scan = registerForActivityResult(ScanContract()) { result ->
        result.contents?.let { scanned = it }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        sendTo = savedInstanceState?.getString("sendTo")
        DevLog.init(this)
        store = Store(this)
        // One listener for the whole process: network changes reach the core.
        Core.watchNetwork(this)
        unlocked = !store.appLock
        // A pairing code can also arrive in the launch intent (tests, sharing).
        intent.getStringExtra("pairCode")?.let { scanned = it }
        // Confirmed in onResume (a prompt can't show before the screen does).
        pendingWake = intent.getStringExtra("wake")
        InstallReceiver.listener = onInstall
        setContent {
            HomeportTheme {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    if (unlocked) App() else Locked { askUnlock() }
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        intent.getStringExtra("wake")?.let { pendingWake = it }
        intent.getStringExtra("pairCode")?.let { scanned = it }
    }

    /** The PC whose "Send files" was tapped, while the person chooses. */
    private var sendTo: String? = null
    private val filePicker = FilePicker(this) { uris ->
        val pc = store.pcs().firstOrNull { it.id == sendTo } ?: return@FilePicker
        TransferService.send(applicationContext, pc.id, pc.name, uris)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString("sendTo", sendTo)
    }

    override fun onResume() {
        super.onResume()
        InstallReceiver.inFront = true
        TransferBoard.appInFront = true
        if (!unlocked) askUnlock() else confirmWake()
        // A confirmation Android asked for while Homeport was in the background.
        InstallReceiver.waitingConfirm?.let { InstallReceiver.waitingConfirm = null; runCatching { startActivity(it) } }
        // Back from the "install unknown apps" setting with it turned on: carry on.
        (upd as? Upd.NeedPermission)?.let { if (canInstall()) startUpdate(it.r) }
        if (store.autoUpdate && System.currentTimeMillis() - store.lastUpdateCheck > UPDATE_EVERY_MS) checkUpdates(manual = false)
    }

    override fun onPause() {
        super.onPause()
        InstallReceiver.inFront = false
        TransferBoard.appInFront = false
    }

    override fun onDestroy() {
        if (InstallReceiver.listener === onInstall) InstallReceiver.listener = null
        super.onDestroy()
    }

    // ------------------------------------------------------------ updates --

    private fun canInstall() = packageManager.canRequestPackageInstalls()

    /** Looks for a newer Homeport. `manual`: asked in Settings, so say what was found. */
    private fun checkUpdates(manual: Boolean) {
        if (checking) return
        checking = true
        if (manual) checkMessage = "Checking…"
        store.lastUpdateCheck = System.currentTimeMillis()
        DevLog.i("update", "check start manual=$manual")
        thread(name = "homeport-update-check") {
            val r = runCatching { Updates.latest(BuildConfig.UPDATE_URL, "phone") }
            runOnUiThread {
                checking = false
                r.onSuccess { rel ->
                    val newer = Updates.isNewer(rel.version, BuildConfig.VERSION_NAME)
                    DevLog.i("update", "check result latest=${rel.version} current=${BuildConfig.VERSION_NAME} newer=$newer")
                    if (newer && (upd is Upd.None || upd is Upd.Ready || upd is Upd.Failed)) upd = Upd.Ready(rel)
                    if (manual) checkMessage = if (newer) "Homeport ${rel.version} is ready: see the Home screen."
                        else "Homeport is up to date (${BuildConfig.VERSION_NAME})."
                }.onFailure { e ->
                    DevLog.w("update", "check failed: ${e.message}")
                    if (manual) checkMessage = "Couldn't check: ${e.message ?: "no connection"}."
                }
            }
        }
    }

    /** Downloads the new version, checks it, and hands it to Android to install. */
    private fun startUpdate(r: Release) {
        if (!canInstall()) {
            upd = Upd.NeedPermission(r)
            runCatching {
                startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName")))
            }
            return
        }
        upd = Upd.Downloading(r, 0)
        thread(name = "homeport-update") {
            try {
                // The list may have changed since it was read (a fixed or newer release).
                val rel = runCatching { Updates.latest(BuildConfig.UPDATE_URL, "phone") }.getOrNull()
                    ?.takeIf { Updates.isNewer(it.version, BuildConfig.VERSION_NAME) } ?: r
                val apk = Updates.download(rel, java.io.File(cacheDir, "updates")) { done, total ->
                    val pct = if (total > 0) (done * 100 / total).toInt() else 0
                    runOnUiThread { if (upd is Upd.Downloading) upd = Upd.Downloading(rel, pct) }
                }
                runOnUiThread { upd = Upd.Installing(rel) }
                Updates.install(applicationContext, apk, confirm = true)
            } catch (e: Exception) {
                runOnUiThread { upd = Upd.Failed(r, e.message ?: "something went wrong") }
            }
        }
    }

    private fun installResult(status: Int, msg: String?) {
        val r = when (val u = upd) {
            is Upd.Installing -> u.r
            is Upd.Downloading -> u.r
            is Upd.Ready -> u.r
            is Upd.Failed -> u.r
            is Upd.NeedPermission -> u.r
            Upd.None -> return
        }
        upd = when (status) {
            // Android is showing its confirmation; on success Homeport restarts as the new version.
            PackageInstaller.STATUS_PENDING_USER_ACTION, PackageInstaller.STATUS_SUCCESS -> Upd.Installing(r)
            PackageInstaller.STATUS_FAILURE_ABORTED -> Upd.Ready(r)
            PackageInstaller.STATUS_FAILURE_STORAGE -> Upd.Failed(r, "the phone is low on storage")
            PackageInstaller.STATUS_FAILURE_CONFLICT, PackageInstaller.STATUS_FAILURE_INCOMPATIBLE ->
                Upd.Failed(r, "Android refused it (${msg ?: "it doesn't match this app"})")
            else -> Upd.Failed(r, msg ?: "Android couldn't install it")
        }
    }

    @Composable
    private fun UpdateCard() {
        val u = upd
        if (u is Upd.None) return
        ElevatedCard(
            Modifier.fillMaxWidth(),
            colors = CardDefaults.elevatedCardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer),
        ) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.SystemUpdate, null, tint = MaterialTheme.colorScheme.onSecondaryContainer)
                    Spacer(Modifier.width(12.dp))
                    val version = when (u) {
                        is Upd.Ready -> u.r.version
                        is Upd.Downloading -> u.r.version
                        is Upd.Installing -> u.r.version
                        is Upd.NeedPermission -> u.r.version
                        is Upd.Failed -> u.r.version
                        Upd.None -> ""
                    }
                    Text(
                        "Homeport $version is ready",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Medium,
                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                    )
                }
                val body = MaterialTheme.colorScheme.onSecondaryContainer
                when (u) {
                    is Upd.Ready -> {
                        if (u.r.notes.isNotBlank()) Text(u.r.notes, color = body, maxLines = 6)
                        Button(onClick = { startUpdate(u.r) }) { Text("Update") }
                    }
                    is Upd.Downloading -> {
                        Text("Downloading… ${u.pct}%", color = body)
                        LinearProgressIndicator(progress = { u.pct / 100f }, modifier = Modifier.fillMaxWidth())
                    }
                    is Upd.Installing -> {
                        Text("Installing. If Android asks, tap Update. Homeport closes when it's done: open it again. Your PCs and settings stay.", color = body)
                        LinearProgressIndicator(Modifier.fillMaxWidth())
                    }
                    is Upd.NeedPermission -> {
                        Text(
                            "To update itself, Homeport needs your OK to install apps: turn on \"Allow from this source\", then come back.",
                            color = body,
                        )
                        Button(onClick = { startUpdate(u.r) }) { Text("Open the setting") }
                    }
                    is Upd.Failed -> {
                        Text("The update didn't work: ${u.reason}.", color = body)
                        Button(onClick = { startUpdate(u.r) }) { Text("Try again") }
                    }
                    Upd.None -> {}
                }
            }
        }
    }

    /** A PC waiting to be woken once the user confirms it's them. */
    private var pendingWake: String? = null
    private var confirming = false

    private fun requestWake(id: String) {
        pendingWake = id
        if (unlocked) confirmWake()
    }

    /**
     * Wakes [pendingWake] after the phone's fingerprint, face or screen lock, so
     * someone holding the unlocked phone can't turn the PC on. Phones without a
     * screen lock have nothing to check against and wake straight away.
     */
    private fun confirmWake() {
        val id = pendingWake ?: return
        if (confirming) return
        val pc = store.pcs().firstOrNull { it.id == id } ?: run { pendingWake = null; return }
        if (!store.confirmWake || !canBiometric(this)) {
            pendingWake = null
            waking = id
            return
        }
        confirming = true
        promptBiometric(this, "Wake ${pc.name}", "Confirm it's you") { ok ->
            confirming = false
            pendingWake = null
            // Cancelled or locked out: don't wake.
            if (ok) waking = id
        }
    }

    override fun onStop() {
        super.onStop()
        if (store.appLock && !isChangingConfigurations) unlocked = false
    }

    private fun askUnlock() {
        if (!canBiometric(this)) {
            unlocked = true // No lock set up on the phone: nothing to check against.
            confirmWake()
            return
        }
        promptBiometric(this, "Unlock Homeport", "Homeport can control your PC") { ok ->
            if (ok) {
                unlocked = true
                // That was the same check: a waiting wake goes ahead.
                pendingWake?.let { waking = it; pendingWake = null }
            }
        }
    }

    private fun startScan() {
        scan.launch(ScanOptions().apply {
            setDesiredBarcodeFormats(ScanOptions.QR_CODE)
            setPrompt("Point at the Homeport code on the screen")
            setBeepEnabled(false)
            setOrientationLocked(false)
        })
    }

    private fun connect(pc: Pc) {
        store.markUsed(pc.id)
        startActivity(Intent(this, SessionActivity::class.java).putExtra("id", pc.id).putExtra("name", pc.name))
    }

    // --------------------------------------------------------------- UI --

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun App() {
        var screen by remember { mutableStateOf(if (scanned != null) Screen.AddPc else Screen.Home) }
        var pcs by remember { mutableStateOf(store.pcs()) }
        val refresh = { pcs = store.pcs() }
        LaunchedEffect(scanned) { if (scanned != null && screen != Screen.AddHelper) screen = Screen.AddPc }
        LaunchedEffect(waking) { if (waking != null) screen = Screen.Waking }
        LifecycleResume { refresh() }
        // Whether each PC answers now: checked when the list shows, then every 20 s while it stays in front.
        val status = remember { mutableStateMapOf<String, PcState>() }
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        LaunchedEffect(screen == Screen.Home) {
            if (screen != Screen.Home) return@LaunchedEffect
            val client = withContext(Dispatchers.IO) { Core.client(store) }
            lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                while (isActive) {
                    coroutineScope {
                        store.pcs().forEach { p ->
                            launch {
                                val up = withContext(Dispatchers.IO) { Core.reachable(client, p.id, 2500) }
                                status[p.id] = if (up) PcState.Online else PcState.Offline
                                if (up) { store.setOnline(p.id); refresh() }
                            }
                        }
                    }
                    delay(20_000)
                }
            }
        }
        val backTo = if (screen == Screen.AddHelper) Screen.Settings else Screen.Home
        BackHandler(enabled = screen != Screen.Home) { waking = null; screen = backTo }

        when (screen) {
            Screen.Home -> HomeScreen(
                pcs = pcs,
                status = status,
                waking = waking,
                onConnect = { connect(it) },
                onWake = { requestWake(it.id) },
                onAdd = { screen = Screen.AddPc },
                onSettings = { screen = Screen.Settings },
                onHelp = { screen = Screen.Help },
                onRename = { pc, name -> store.renamePc(pc.id, name); refresh() },
                onRemove = { store.removePc(it.id); refresh() },
            )
            Screen.AddPc, Screen.AddHelper -> AddPcScreen(
                helperMode = screen == Screen.AddHelper,
                onBack = { scanned = null; screen = backTo; refresh() },
                onConnect = { pc -> scanned = null; refresh(); screen = Screen.Home; connect(pc) },
            )
            Screen.Settings -> SettingsScreen(onBack = { screen = Screen.Home }, onAddHelper = { screen = Screen.AddHelper })
            Screen.Help -> HelpScreen(onBack = { screen = Screen.Home })
            Screen.Waking -> {
                val pc = pcs.firstOrNull { it.id == waking }
                if (pc == null) {
                    LaunchedEffect(Unit) { waking = null; screen = Screen.Home }
                } else {
                    WakingScreen(
                        pc,
                        onBack = { waking = null; screen = Screen.Home },
                        onOnline = { waking = null; screen = Screen.Home; connect(pc) },
                        onSetUpHelper = { waking = null; screen = Screen.AddHelper },
                    )
                }
            }
        }
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun HomeScreen(
        pcs: List<Pc>,
        status: Map<String, PcState>,
        waking: String?,
        onConnect: (Pc) -> Unit,
        onWake: (Pc) -> Unit,
        onAdd: () -> Unit,
        onSettings: () -> Unit,
        onHelp: () -> Unit,
        onRename: (Pc, String) -> Unit,
        onRemove: (Pc) -> Unit,
    ) {
        var renaming by remember { mutableStateOf<Pc?>(null) }
        var removing by remember { mutableStateOf<Pc?>(null) }
        Scaffold(
            topBar = {
                val actions: @Composable RowScope.() -> Unit = {
                    IconButton(onClick = onHelp) { Icon(Icons.AutoMirrored.Filled.HelpOutline, "Help") }
                    IconButton(onClick = onSettings) { Icon(Icons.Default.Settings, "Settings") }
                }
                // A phone held sideways is short: the large title would take half the screen.
                if (LocalConfiguration.current.screenHeightDp < 480) {
                    TopAppBar(title = { Text("Homeport") }, actions = actions)
                } else {
                    LargeTopAppBar(title = { Text("Homeport") }, actions = actions)
                }
            },
            floatingActionButton = {
                if (pcs.isNotEmpty()) {
                    // The button's text isn't read out by screen readers (Material hides it), so the icon carries the name.
                    ExtendedFloatingActionButton(onClick = onAdd, icon = { Icon(Icons.Default.Add, "Add PC") }, text = { Text("Add PC") })
                }
            },
        ) { pad ->
            if (pcs.isEmpty()) {
                // A phone held sideways is short, the same rule the top bar uses: tighter spacing, so the icon,
                // both texts and the whole button are in view at once. It still scrolls, for large text or the update card.
                val sideways = LocalConfiguration.current.screenHeightDp < 480
                Column(
                    // Scrolls, so the button can be reached on a phone held sideways.
                    Modifier.padding(pad).fillMaxSize().verticalScroll(rememberScrollState()).padding(if (sideways) 12.dp else 32.dp),
                    verticalArrangement = if (sideways) Arrangement.Top else Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    UpdateCard()
                    if (upd !is Upd.None) Spacer(Modifier.height(if (sideways) 12.dp else 24.dp))
                    Box(
                        Modifier.size(if (sideways) 56.dp else 96.dp).clip(RoundedCornerShape(if (sideways) 16.dp else 28.dp)).background(MaterialTheme.colorScheme.primaryContainer),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Default.DesktopWindows, null, Modifier.size(if (sideways) 32.dp else 52.dp), tint = MaterialTheme.colorScheme.onPrimaryContainer)
                    }
                    Spacer(Modifier.height(if (sideways) 8.dp else 24.dp))
                    Text("Control your PC from here", style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
                    Spacer(Modifier.height(if (sideways) 4.dp else 8.dp))
                    Text(
                        "Pair this phone with your SteamOS PC once. After that, tap the PC to see and use its screen from anywhere.",
                        style = MaterialTheme.typography.bodyLarge,
                        textAlign = TextAlign.Center,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(if (sideways) 8.dp else 28.dp))
                    Button(onClick = onAdd, contentPadding = PaddingValues(horizontal = 28.dp, vertical = 14.dp)) {
                        Icon(Icons.Default.Add, null)
                        Spacer(Modifier.width(8.dp))
                        Text("Add your PC")
                    }
                }
            } else {
                LazyColumn(
                    Modifier.padding(pad).fillMaxSize(),
                    contentPadding = PaddingValues(16.dp, 8.dp, 16.dp, 96.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    if (upd !is Upd.None) item(key = "update") { UpdateCard() }
                    items(pcs, key = { it.id }) { pc ->
                        PcCard(
                            pc, status[pc.id] ?: PcState.Checking, waking == pc.id,
                            onClick = { onConnect(pc) }, onWake = { onWake(pc) },
                            onRename = { renaming = pc }, onRemove = { removing = pc },
                        )
                    }
                }
            }
        }

        renaming?.let { pc ->
            var name by remember(pc.id) { mutableStateOf(pc.name) }
            AlertDialog(
                onDismissRequest = { renaming = null },
                title = { Text("Rename PC") },
                text = {
                    OutlinedTextField(
                        name, { name = it }, singleLine = true, label = { Text("Name") },
                        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words),
                    )
                },
                confirmButton = {
                    TextButton(enabled = name.isNotBlank(), onClick = { onRename(pc, name.trim()); renaming = null }) { Text("Save") }
                },
                dismissButton = { TextButton(onClick = { renaming = null }) { Text("Cancel") } },
            )
        }
        removing?.let { pc ->
            AlertDialog(
                onDismissRequest = { removing = null },
                icon = { Icon(Icons.Default.DeleteOutline, null) },
                title = { Text("Remove ${pc.name}?") },
                text = { Text("To use it again you'll pair again. To also block this phone on the PC, remove it under Phones in Homeport there.") },
                confirmButton = { TextButton(onClick = { onRemove(pc); removing = null }) { Text("Remove") } },
                dismissButton = { TextButton(onClick = { removing = null }) { Text("Cancel") } },
            )
        }
    }

    private enum class PcState { Checking, Online, Offline }

    /** "just now", "5 min ago", "3 h ago", "yesterday", "5 days ago". */
    private fun agoText(then: Long): String {
        val mins = ((System.currentTimeMillis() - then) / 60_000).coerceAtLeast(0)
        return when {
            mins < 1 -> "just now"
            mins < 60 -> "$mins min ago"
            mins < 24 * 60 -> "${mins / 60} h ago"
            mins < 48 * 60 -> "yesterday"
            else -> "${mins / (24 * 60)} days ago"
        }
    }

    /** The PC's icon; on a PC that can be woken, holding it for 3 s wakes the PC (a ring fills while held). */
    @Composable
    private fun PcIcon(canWake: Boolean, onWake: () -> Unit) {
        val progress = remember { Animatable(0f) }
        val scope = rememberCoroutineScope()
        val haptic = LocalHapticFeedback.current
        val ringColor = MaterialTheme.colorScheme.primary
        val wakeNow by rememberUpdatedState(onWake)
        var m = Modifier.size(56.dp)
        if (canWake) {
            m = m.semantics {
                contentDescription = "Wake PC (hold)"
                customActions = listOf(CustomAccessibilityAction("Wake PC") { wakeNow(); true })
            }.pointerInput(Unit) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    val t0 = System.currentTimeMillis()
                    scope.launch { progress.snapTo(0f); progress.animateTo(1f, tween(HOLD_MS, easing = LinearEasing)) }
                    val up = withTimeoutOrNull(HOLD_MS.toLong()) { waitForUpOrCancellation() }
                    if (up == null && System.currentTimeMillis() - t0 >= HOLD_MS - 50) {
                        // Held long enough (a null from the wait itself, before the time, is a cancelled touch).
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        scope.launch { progress.snapTo(0f) }
                        wakeNow()
                        // Swallow the lift so it isn't also a tap on the card.
                        waitForUpOrCancellation()?.consume()
                    } else {
                        scope.launch { progress.snapTo(0f) }
                        // A quick tap goes through to the card (connect); a held-and-let-go is cancelled.
                        if (up != null && System.currentTimeMillis() - t0 > 300) up.consume()
                    }
                }
            }
        }
        Box(m, contentAlignment = Alignment.Center) {
            Box(
                Modifier.size(56.dp).clip(RoundedCornerShape(16.dp)).background(MaterialTheme.colorScheme.primaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Default.DesktopWindows, null, tint = MaterialTheme.colorScheme.onPrimaryContainer)
            }
            if (canWake) {
                Canvas(Modifier.size(56.dp)) {
                    val p = progress.value
                    if (p > 0f) {
                        val w = 4.dp.toPx()
                        drawArc(
                            ringColor, startAngle = -90f, sweepAngle = 360f * p, useCenter = false,
                            topLeft = Offset(w / 2, w / 2), size = Size(size.width - w, size.height - w),
                            style = Stroke(w, cap = StrokeCap.Round),
                        )
                    }
                }
            }
        }
    }

    @Composable
    private fun PcCard(
        pc: Pc, state: PcState, isWaking: Boolean,
        onClick: () -> Unit, onWake: () -> Unit, onRename: () -> Unit, onRemove: () -> Unit,
    ) {
        var menu by remember { mutableStateOf(false) }
        // Quick actions the PC offers (for example AI mode / Game mode), asked for while it's online.
        val online = state == PcState.Online && !isWaking
        var actions by remember(pc.id) { mutableStateOf<List<Pair<String, String>>>(emptyList()) }
        var actionsMenu by remember { mutableStateOf(false) }
        var running by remember { mutableStateOf<String?>(null) }
        var result by remember { mutableStateOf<Pair<String, String>?>(null) }
        val scope = rememberCoroutineScope()
        LaunchedEffect(pc.id, online) {
            if (!online) return@LaunchedEffect
            actions = withContext(Dispatchers.IO) {
                try {
                    Core.pcActions(Core.client(store), pc.id).lines().filter { it.isNotBlank() }.mapNotNull {
                        val parts = it.split("\t")
                        if (parts.size >= 2) parts[0] to parts[1] else null
                    }
                } catch (e: Exception) {
                    // Older PCs don't know about actions; just show no button.
                    DevLog.i("actions", "none: ${e.message}")
                    emptyList()
                }
            }
        }
        fun run(id: String, label: String) {
            running = label
            scope.launch {
                val r = withContext(Dispatchers.IO) {
                    try {
                        label to Core.runPcAction(Core.client(store), pc.id, id)
                    } catch (e: Exception) {
                        DevLog.w("actions", "$id failed: ${e.message}")
                        "$label didn't work" to (e.message ?: "Something went wrong.")
                    }
                }
                running = null
                result = r
            }
        }
        val canWake = pc.macs.isNotEmpty() // Known once the phone has connected to this PC (since 0.5).
        val asleep = state == PcState.Offline && !isWaking
        ElevatedCard(onClick = onClick, Modifier.fillMaxWidth()) {
            Row(Modifier.padding(start = 16.dp, top = 14.dp, bottom = 14.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                PcIcon(canWake, onWake)
                Spacer(Modifier.width(14.dp))
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        pc.name, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Medium,
                        maxLines = 2, overflow = TextOverflow.Ellipsis, // Two, or "PC actions" next to it cuts most names off.
                    )
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(
                            Modifier.size(8.dp).clip(CircleShape).background(
                                if (state == PcState.Online && !isWaking) GoodGreen else MaterialTheme.colorScheme.outline,
                            ),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            when {
                                isWaking -> "Waking\u2026"
                                state == PcState.Online -> "Online"
                                state == PcState.Checking -> "Checking\u2026"
                                else -> "Asleep or off"
                            },
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                        )
                    }
                    // Second line only when the PC isn't answering: when it was last seen, and how to wake it.
                    if (asleep) {
                        val hint = listOfNotNull(
                            if (pc.lastOnline > 0) "Last online " + agoText(pc.lastOnline) else null,
                            if (canWake) "hold the icon to wake" else null,
                        ).joinToString(" \u00b7 ").replaceFirstChar { it.uppercase() }
                        if (hint.isNotEmpty()) Text(
                            hint, style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                if (running != null) {
                    Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
                    }
                } else if (online && actions.isNotEmpty()) Box {
                    IconButton(onClick = { actionsMenu = true }) { Icon(Icons.Default.Tune, "PC actions") }
                    DropdownMenu(actionsMenu, { actionsMenu = false }) {
                        actions.forEach { (id, label) ->
                            DropdownMenuItem(text = { Text(label) }, onClick = { actionsMenu = false; run(id, label) })
                        }
                    }
                }
                Box {
                    IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, "More") }
                    DropdownMenu(menu, { menu = false }) {
                        DropdownMenuItem(text = { Text("Rename") }, leadingIcon = { Icon(Icons.Default.Edit, null) }, onClick = { menu = false; onRename() })
                        DropdownMenuItem(text = { Text("Remove") }, leadingIcon = { Icon(Icons.Default.DeleteOutline, null) }, onClick = { menu = false; onRemove() })
                    }
                }
            }
            // Works without connecting: the files go straight into the PC's Downloads.
            if (online) FilledTonalButton(
                onClick = { sendTo = pc.id; filePicker.open() },
                modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 14.dp).fillMaxWidth(),
            ) {
                Icon(Icons.Default.UploadFile, null, Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text("Send files")
            }
        }
        result?.let { (title, text) ->
            AlertDialog(
                onDismissRequest = { result = null },
                title = { Text(title) },
                text = { Text(text) },
                confirmButton = { TextButton(onClick = { result = null }) { Text("OK") } },
            )
        }
    }

    private sealed interface PairState {
        data object Idle : PairState
        data object Working : PairState
        /** `pc` is null when a wake helper was paired. */
        data class Done(val name: String, val pc: Pc?) : PairState
        data class Failed(val reason: String) : PairState
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun AddPcScreen(helperMode: Boolean, onBack: () -> Unit, onConnect: (Pc) -> Unit) {
        var state by remember { mutableStateOf<PairState>(PairState.Idle) }
        var typing by remember { mutableStateOf(false) }
        var code by remember { mutableStateOf("") }
        val scope = rememberCoroutineScope()
        val phoneName = deviceName(this)

        fun pair(c: String) {
            state = PairState.Working
            scope.launch {
                state = withContext(Dispatchers.IO) {
                    try {
                        val parts = Core.pair(Core.client(store), c.filterNot { it.isWhitespace() }, phoneName).split("\n")
                        val (id, name) = parts
                        DevLog.i("pair", "success pc=$name kind=${parts.getOrNull(2)}")
                        // Either kind of code works on either screen.
                        if (parts.getOrNull(2) == "helper") {
                            store.saveHelper(Helper(id, name))
                            PairState.Done(name, null)
                        } else {
                            val pc = Pc(id, name)
                            store.savePc(pc)
                            PairState.Done(name, pc)
                        }
                    } catch (e: Exception) {
                        DevLog.w("pair", "failed: ${e.message}")
                        PairState.Failed(e.message ?: "Something went wrong.")
                    }
                }
            }
        }
        LaunchedEffect(scanned) { scanned?.let { scanned = null; pair(it) } }

        Scaffold(topBar = {
            TopAppBar(
                title = { Text(if (helperMode) "Add a wake helper" else "Add a PC") },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
            )
        }) { pad ->
            Column(Modifier.padding(pad).fillMaxSize().padding(24.dp)) {
                when (val s = state) {
                    PairState.Working -> Centered {
                        CircularProgressIndicator()
                        Spacer(Modifier.height(20.dp))
                        Text(if (helperMode) "Pairing with the wake helper…" else "Pairing with your PC…", style = MaterialTheme.typography.titleMedium)
                    }
                    is PairState.Done -> Centered {
                        Box(Modifier.size(80.dp).clip(CircleShape).background(GoodGreen), contentAlignment = Alignment.Center) {
                            Icon(Icons.Default.Check, null, Modifier.size(48.dp), tint = MaterialTheme.colorScheme.surface)
                        }
                        Spacer(Modifier.height(20.dp))
                        Text("Paired with ${s.name}", style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
                        Spacer(Modifier.height(8.dp))
                        if (s.pc != null) {
                            Text("You can now connect to it from anywhere.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Spacer(Modifier.height(28.dp))
                            Button(onClick = { onConnect(s.pc) }) { Text("Connect now") }
                            TextButton(onClick = onBack) { Text("Done") }
                        } else {
                            Text(
                                "It can now wake your PCs while you're away. Hold a PC's icon to wake it.",
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                textAlign = TextAlign.Center,
                            )
                            Spacer(Modifier.height(28.dp))
                            Button(onClick = onBack) { Text("Done") }
                        }
                    }
                    else -> Column(Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState())) {
                        if (s is PairState.Failed) {
                            Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer)) {
                                Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                                    Icon(Icons.Default.ErrorOutline, null, tint = MaterialTheme.colorScheme.onErrorContainer)
                                    Spacer(Modifier.width(12.dp))
                                    Text("Pairing didn't work: ${s.reason}", color = MaterialTheme.colorScheme.onErrorContainer)
                                }
                            }
                            Spacer(Modifier.height(20.dp))
                        }
                        if (helperMode) {
                            Text("On your TV", style = MaterialTheme.typography.titleMedium)
                            Spacer(Modifier.height(12.dp))
                            Step(1, "Open Homeport Wake Helper (install it on the TV first).")
                            Step(2, "Choose \"Pair a phone\". A code appears.")
                            Step(3, "Scan it with this phone.")
                        } else {
                            Text("On your PC", style = MaterialTheme.typography.titleMedium)
                            Spacer(Modifier.height(12.dp))
                            Step(1, "Open Homeport from the app menu, or click its icon in the system tray.")
                            Step(2, "Click \"Pair a phone\". A code appears.")
                            Step(3, "Scan it with this phone.")
                        }
                        Spacer(Modifier.height(28.dp))
                        Button(
                            onClick = { startScan() },
                            Modifier.fillMaxWidth().height(56.dp),
                        ) {
                            Icon(Icons.Default.QrCodeScanner, null)
                            Spacer(Modifier.width(10.dp))
                            Text("Scan code", style = MaterialTheme.typography.titleMedium)
                        }
                        Spacer(Modifier.height(8.dp))
                        if (!typing) {
                            TextButton(onClick = { typing = true }, Modifier.fillMaxWidth()) { Text("Type the code instead") }
                        } else {
                            Spacer(Modifier.height(8.dp))
                            OutlinedTextField(
                                code,
                                { v ->
                                    // Enter (on-screen or a real keyboard) pairs, like the Go key.
                                    if ('\n' in v && v.trim().startsWith("homeport")) { code = v.replace("\n", ""); pair(code) } else code = v
                                },
                                Modifier.fillMaxWidth(),
                                label = { Text("Pairing code") },
                                placeholder = { Text("homeport1:…") },
                                minLines = 2,
                                maxLines = 4,
                                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go, autoCorrectEnabled = false),
                                keyboardActions = KeyboardActions(onGo = { if (code.trim().startsWith("homeport")) pair(code) }),
                            )
                            Spacer(Modifier.height(8.dp))
                            FilledTonalButton(
                                onClick = { pair(code) },
                                enabled = code.trim().startsWith("homeport1:") || code.trim().startsWith("homeportwake1:"),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text("Pair")
                            }
                        }
                    }
                }
            }
        }
    }

    @Composable
    private fun Step(n: Int, text: String) {
        Row(Modifier.padding(vertical = 6.dp), verticalAlignment = Alignment.Top) {
            Box(
                Modifier.size(28.dp).clip(CircleShape).background(MaterialTheme.colorScheme.primaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                Text("$n", color = MaterialTheme.colorScheme.onPrimaryContainer, fontWeight = FontWeight.Bold)
            }
            Spacer(Modifier.width(14.dp))
            Text(text, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(top = 3.dp))
        }
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun SettingsScreen(onBack: () -> Unit, onAddHelper: () -> Unit) {
        var touch by remember { mutableStateOf(store.touchMode) }
        var fixedCur by remember { mutableStateOf(store.fixedCursor) }
        var speed by remember { mutableFloatStateOf(store.pointerSpeed) }
        var scrollSpeed by remember { mutableFloatStateOf(store.scrollSpeed) }
        var scrollInv by remember { mutableStateOf(store.scrollInverted) }
        var quality by remember { mutableIntStateOf(store.kbps) }
        var lock by remember { mutableStateOf(store.appLock) }
        var confirmWake by remember { mutableStateOf(store.confirmWake) }
        var autoKb by remember { mutableStateOf(store.autoKeyboard) }
        var latency by remember { mutableStateOf(store.showLatency) }
        var mutePc by remember { mutableStateOf(store.mutePc) }
        var autoMic by remember { mutableStateOf(store.autoMic) }
        var autoUpdate by remember { mutableStateOf(store.autoUpdate) }
        Scaffold(topBar = {
            TopAppBar(
                title = { Text("Settings") },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
            )
        }) { pad ->
            Column(Modifier.padding(pad).fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 8.dp)) {
                WakeHelpersSection(onAddHelper)
                SectionTitle("Controls")
                ListItem(
                    headlineContent = { Text("Start in touch mode") },
                    supportingContent = { Text("Off: the screen works like a laptop trackpad (recommended).") },
                    leadingContent = { Icon(Icons.Default.TouchApp, null) },
                    trailingContent = { Switch(touch, { touch = it; store.touchMode = it }) },
                )
                ListItem(
                    headlineContent = { Text("Fixed cursor") },
                    supportingContent = { Text("On: the cursor stays in the middle of the screen and the picture slides under it (fixed). Off: the cursor moves freely over the picture and the screen follows it (dynamic).") },
                    leadingContent = { Icon(Icons.Default.Mouse, null) },
                    trailingContent = { Switch(fixedCur, { fixedCur = it; store.fixedCursor = it }) },
                )
                ListItem(
                    headlineContent = { Text("Pointer speed") },
                    supportingContent = {
                        Slider(speed, { speed = it }, valueRange = 0.25f..1.5f, onValueChangeFinished = { store.pointerSpeed = speed })
                    },
                    leadingContent = { Icon(Icons.Default.Mouse, null) },
                )
                ListItem(
                    headlineContent = { Text("Scroll speed") },
                    supportingContent = {
                        Column {
                            Slider(scrollSpeed, { scrollSpeed = it }, valueRange = 0.05f..0.75f, onValueChangeFinished = { store.scrollSpeed = scrollSpeed })
                            Text(
                                "${"%.2f".format(scrollSpeed)}x: slower to the left, faster to the right",
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                    },
                    leadingContent = { Icon(Icons.Default.SwapVert, null) },
                )
                ListItem(
                    headlineContent = { Text("Scroll direction") },
                    supportingContent = { Text("On (standard): the page moves like a mouse wheel. Off: the page follows your fingers like a touchscreen.") },
                    leadingContent = { Icon(Icons.Default.ArrowUpward, null) },
                    trailingContent = { Switch(scrollInv, { scrollInv = it; store.scrollInverted = it }) },
                )
                ListItem(
                    headlineContent = { Text("Open the keyboard automatically") },
                    supportingContent = { Text("When you tap a text box on the PC") },
                    leadingContent = { Icon(Icons.Default.Keyboard, null) },
                    trailingContent = { Switch(autoKb, { autoKb = it; store.autoKeyboard = it }) },
                )
                SectionTitle("Picture")
                QUALITIES.forEach { (label, kbps, fps) ->
                    ListItem(
                        headlineContent = { Text(label) },
                        supportingContent = { Text(qualityLabel(kbps, fps)) },
                        leadingContent = { RadioButton(quality == kbps, { quality = kbps; store.kbps = kbps; store.fps = fps }) },
                        modifier = Modifier.clickable { quality = kbps; store.kbps = kbps; store.fps = fps },
                    )
                }
                ListItem(
                    headlineContent = { Text("Show connection speed") },
                    leadingContent = { Icon(Icons.Default.Speed, null) },
                    trailingContent = { Switch(latency, { latency = it; store.showLatency = it }) },
                )
                SectionTitle("Sound")
                ListItem(
                    headlineContent = { Text("Mute the PC's speakers while connected") },
                    supportingContent = { Text("The PC's sound plays only on this phone. Its speakers come back on when you disconnect.") },
                    leadingContent = { Icon(Icons.AutoMirrored.Filled.VolumeOff, null) },
                    trailingContent = { Switch(mutePc, { mutePc = it; store.mutePc = it }) },
                )
                ListItem(
                    headlineContent = { Text("Turn microphone on automatically") },
                    supportingContent = { Text("Send this phone's microphone to the PC as soon as you connect. Tap the green Mic bar to mute anytime.") },
                    leadingContent = { Icon(Icons.Default.Mic, null) },
                    trailingContent = { Switch(autoMic, null) },
                    modifier = Modifier.toggleable(
                        value = autoMic,
                        role = Role.Switch,
                        onValueChange = { autoMic = it; store.autoMic = it },
                    ),
                )
                SectionTitle("Security")
                ListItem(
                    headlineContent = { Text("Lock Homeport") },
                    supportingContent = { Text("Ask for your fingerprint, face or screen lock when Homeport opens.") },
                    leadingContent = { Icon(Icons.Default.Lock, null) },
                    trailingContent = { Switch(lock, { lock = it; store.appLock = it }) },
                )
                ListItem(
                    headlineContent = { Text("Confirm before waking a PC") },
                    supportingContent = { Text("Ask for your fingerprint, face or screen lock when you wake a PC.") },
                    leadingContent = { Icon(Icons.Default.PowerSettingsNew, null) },
                    trailingContent = { Switch(confirmWake, { confirmWake = it; store.confirmWake = it }) },
                )
                SectionTitle("Updates")
                ListItem(
                    headlineContent = { Text("Check for updates automatically") },
                    supportingContent = { Text("Now and then when Homeport opens. You choose when to install.") },
                    leadingContent = { Icon(Icons.Default.Update, null) },
                    trailingContent = { Switch(autoUpdate, { autoUpdate = it; store.autoUpdate = it }) },
                )
                ListItem(
                    headlineContent = { Text("Check for updates") },
                    supportingContent = { Text(checkMessage ?: "This is Homeport ${BuildConfig.VERSION_NAME}.") },
                    leadingContent = { Icon(Icons.Default.SystemUpdate, null) },
                    modifier = Modifier.clickable(enabled = !checking) { checkUpdates(manual = true) },
                )
                SectionTitle("Developer log")
                ListItem(
                    headlineContent = { Text("Developer log") },
                    supportingContent = { Text("Detailed notes that help find problems. Stays on this phone.") },
                    leadingContent = { Icon(Icons.Default.Info, null) },
                    trailingContent = { TextButton(onClick = { shareDevLog() }) { Text("Share") } },
                )
                SectionTitle("About")
                ListItem(
                    headlineContent = { Text("Homeport ${packageManager.getPackageInfo(packageName, 0).versionName}") },
                    supportingContent = { Text("This phone's id: " + Core.myId(Core.client(store)).take(16) + "…") },
                    leadingContent = { Icon(Icons.Default.Info, null) },
                )
            }
        }
    }

    /** Shares the developer log files as one plain-text message (the newest part, so it fits). */
    private fun shareDevLog() {
        val sb = StringBuilder()
        for (f in DevLog.files()) {
            val t = runCatching { f.readText() }.getOrDefault("")
            sb.append("===== ").append(f.name).append(" =====\n").append(t.takeLast(200_000)).append('\n')
        }
        if (sb.isEmpty()) sb.append("The developer log is empty.")
        DevLog.i("devlog", "share requested")
        val send = android.content.Intent(android.content.Intent.ACTION_SEND).apply {
            type = "text/plain"
            putExtra(android.content.Intent.EXTRA_SUBJECT, "Homeport developer log")
            putExtra(android.content.Intent.EXTRA_TEXT, sb.toString())
        }
        startActivity(android.content.Intent.createChooser(send, "Share developer log"))
    }

    // ------------------------------------------------------------ waking --

    private enum class StepState { Running, Done, Failed, Skipped }

    private data class WakeStep(val text: String, val state: StepState)

    /**
     * Sends the wake signal every way available, then waits for the PC to answer:
     * directly on the network this phone is on (works at home), and through each
     * paired wake helper (works from anywhere).
     */
    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun WakingScreen(pc: Pc, onBack: () -> Unit, onOnline: () -> Unit, onSetUpHelper: () -> Unit) {
        var steps by remember { mutableStateOf(listOf<WakeStep>()) }
        var failure by remember { mutableStateOf<String?>(null) }
        var noWay by remember { mutableStateOf(false) }
        var round by remember { mutableIntStateOf(0) }

        LaunchedEffect(pc.id, round) {
            steps = listOf()
            failure = null
            noWay = false
            fun set(i: Int, st: WakeStep) {
                steps = steps.toMutableList().also { if (i < it.size) it[i] = st else it.add(st) }
            }
            val client = withContext(Dispatchers.IO) { Core.client(store) }
            val helpers = store.helpers()
            // Asks everything that can wake the PC; returns how many ways worked.
            suspend fun sendAll(show: Boolean): Int = coroutineScope {
                // Steps update on the main thread; only the network calls run in the background.
                val local = async {
                    val bc = LocalNet.broadcasts(this@MainActivity)
                    val i = 0
                    if (bc == null) {
                        if (show) set(i, WakeStep("Not on Wi-Fi, so not sent from this phone", StepState.Skipped))
                        0
                    } else {
                        if (show) set(i, WakeStep("Sending the wake signal on this Wi-Fi…", StepState.Running))
                        val n = withContext(Dispatchers.IO) { Core.wakeLocal(pc.macs, bc) }
                        if (show) set(i, if (n > 0) WakeStep("Sent the wake signal on this Wi-Fi", StepState.Done)
                            else WakeStep("Couldn't send on this Wi-Fi", StepState.Failed))
                        if (n > 0) 1 else 0
                    }
                }
                val viaHelpers = helpers.mapIndexed { k, h ->
                    async {
                        val i = 1 + k
                        if (show) set(i, WakeStep("Asking ${h.name}…", StepState.Running))
                        try {
                            val name = withContext(Dispatchers.IO) { Core.wakeVia(client, h.id, pc.name, pc.macs) }
                            if (show) set(i, WakeStep("$name sent the wake signal", StepState.Done))
                            1
                        } catch (e: Exception) {
                            if (show) set(i, WakeStep("${h.name}: ${e.message ?: "didn't answer"}", StepState.Failed))
                            0
                        }
                    }
                }
                (listOf(local) + viaHelpers).awaitAll().sum()
            }

            // Send at once; the "already awake?" check runs alongside (a wake packet to an awake PC does no harm).
            val t0 = System.currentTimeMillis()
            fun secs() = "%.1f s".format((System.currentTimeMillis() - t0) / 1000.0)
            val sendFirst = async { sendAll(show = true) }
            val awake = async(Dispatchers.IO) { Core.reachable(client, pc.id, 2500) }
            if (awake.await()) {
                sendFirst.cancel()
                DevLog.i("wake", "already online at ${secs()}")
                onOnline()
                return@LaunchedEffect
            }
            val ways = sendFirst.await()
            DevLog.i("wake", "first send at 0.0 s, ways=$ways")
            if (ways == 0) {
                noWay = helpers.isEmpty()
                failure = if (helpers.isEmpty())
                    "This phone isn't on Wi-Fi and no wake helper is set up, so nothing could wake ${pc.name}."
                else "Nothing could send the wake signal. Check that the wake helper is plugged in and online."
                return@LaunchedEffect
            }
            val wait = steps.size
            set(wait, WakeStep("Waiting for ${pc.name} to come online\u2026", StepState.Running))
            // A wake packet can get lost: send again after 3, 8 and 15 s, then every 30 s.
            // Resends run on their own clock, so a slow "is it back?" check never delays them.
            val resender = launch {
                listOf(3, 8, 15, 45, 75, 105).forEachIndexed { n, at ->
                    delay((at * 1000L - (System.currentTimeMillis() - t0)).coerceAtLeast(0))
                    DevLog.i("wake", "resend ${n + 1} at ${secs()}")
                    sendAll(show = false)
                }
            }
            while (isActive && System.currentTimeMillis() - t0 < 120_000) {
                val tryStart = System.currentTimeMillis()
                if (withContext(Dispatchers.IO) { Core.reachable(client, pc.id, 2500) }) {
                    resender.cancel()
                    set(wait, WakeStep("${pc.name} is online", StepState.Done))
                    DevLog.i("wake", "online at ${secs()}")
                    onOnline()
                    return@LaunchedEffect
                }
                // At most one try a second, also when a try fails at once (e.g. no internet).
                delay((1000 - (System.currentTimeMillis() - tryStart)).coerceAtLeast(0))
            }
            resender.cancel()
            set(wait, WakeStep("${pc.name} didn't come online", StepState.Failed))
            failure = "The wake signal went out, but ${pc.name} didn't answer within 2 minutes."
        }

        Scaffold(topBar = {
            TopAppBar(
                title = { Text("Wake ${pc.name}") },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
            )
        }) { pad ->
            Column(
                Modifier.padding(pad).fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Box(
                    Modifier.size(96.dp).clip(RoundedCornerShape(28.dp)).background(MaterialTheme.colorScheme.primaryContainer),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Default.PowerSettingsNew, null, Modifier.size(52.dp), tint = MaterialTheme.colorScheme.onPrimaryContainer)
                }
                Spacer(Modifier.height(20.dp))
                Text(
                    if (failure == null) "Waking ${pc.name}…" else "${pc.name} didn't wake up",
                    style = MaterialTheme.typography.headlineSmall,
                    textAlign = TextAlign.Center,
                )
                if (failure == null) {
                    Spacer(Modifier.height(6.dp))
                    Text("This usually takes 5–30 seconds.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Spacer(Modifier.height(24.dp))
                ElevatedCard(Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(vertical = 8.dp)) {
                        if (steps.isEmpty()) StepRow(WakeStep("Checking whether ${pc.name} is already on…", StepState.Running))
                        steps.forEach { StepRow(it) }
                    }
                }
                failure?.let { f ->
                    Spacer(Modifier.height(20.dp))
                    Text(f, style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center)
                    Spacer(Modifier.height(12.dp))
                    if (!noWay) {
                        Text(
                            "The PC needs a network cable plugged in, and power. Waking from sleep works on most PCs; " +
                                "from shut down only on some. If it never wakes, turn on \"Wake on LAN\" (or \"Resume by PCI-E\") " +
                                "in the PC's BIOS.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                        )
                    }
                    Spacer(Modifier.height(24.dp))
                    if (noWay) {
                        Button(onClick = onSetUpHelper) { Text("Set up a wake helper") }
                        Spacer(Modifier.height(8.dp))
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        OutlinedButton(onClick = { round++ }) { Text("Try again") }
                        TextButton(onClick = onBack) { Text("Back") }
                    }
                } ?: run {
                    Spacer(Modifier.height(24.dp))
                    OutlinedButton(onClick = onBack) { Text("Cancel") }
                }
            }
        }
    }

    @Composable
    private fun StepRow(step: WakeStep) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(28.dp), contentAlignment = Alignment.Center) {
                when (step.state) {
                    StepState.Running -> CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 3.dp)
                    StepState.Done -> Box(Modifier.size(28.dp).clip(CircleShape).background(GoodGreen), contentAlignment = Alignment.Center) {
                        Icon(Icons.Default.Check, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.surface)
                    }
                    StepState.Failed -> Icon(Icons.Default.ErrorOutline, null, tint = MaterialTheme.colorScheme.error)
                    StepState.Skipped -> Icon(Icons.Default.RemoveCircleOutline, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Spacer(Modifier.width(16.dp))
            Text(
                step.text,
                style = MaterialTheme.typography.bodyLarge,
                color = if (step.state == StepState.Skipped) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
            )
        }
    }

    /** Settings: the paired wake helpers, a status check for each, and adding one. */
    @Composable
    private fun WakeHelpersSection(onAddHelper: () -> Unit) {
        var helpers by remember { mutableStateOf(store.helpers()) }
        val status = remember { mutableStateMapOf<String, String>() }
        var removing by remember { mutableStateOf<Helper?>(null) }
        val scope = rememberCoroutineScope()
        fun check(h: Helper) {
            status[h.id] = "Checking…"
            scope.launch {
                status[h.id] = withContext(Dispatchers.IO) {
                    try {
                        val lines = Core.helperStatus(Core.client(store), h.id).split("\n")
                        val up = lines.getOrNull(2)?.toLongOrNull() ?: 0
                        val since = DateUtils.getRelativeTimeSpanString(System.currentTimeMillis() - up * 1000)
                        "Ready · started $since"
                    } catch (e: Exception) {
                        "Can't reach it: ${e.message ?: "no answer"}"
                    }
                }
            }
        }
        LaunchedEffect(helpers) { helpers.forEach { if (it.id !in status) check(it) } }

        SectionTitle("Waking your PC")
        helpers.forEach { h ->
            ListItem(
                headlineContent = { Text(h.name) },
                supportingContent = { Text(status[h.id] ?: "") },
                leadingContent = { Icon(Icons.Default.Tv, null) },
                trailingContent = { IconButton(onClick = { removing = h }) { Icon(Icons.Default.DeleteOutline, "Remove ${h.name}") } },
                modifier = Modifier.clickable { check(h) },
            )
        }
        ListItem(
            headlineContent = { Text("Add a wake helper") },
            leadingContent = { Icon(Icons.Default.Add, null) },
            modifier = Modifier.clickable(onClick = onAddHelper),
        )
        Text(
            "A wake helper is a device at home that stays on, like a TV with the Homeport Wake Helper app. " +
                "When you're away, it wakes your sleeping PC for you. On the home Wi-Fi this phone wakes it by itself.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )
        removing?.let { h ->
            AlertDialog(
                onDismissRequest = { removing = null },
                icon = { Icon(Icons.Default.DeleteOutline, null) },
                title = { Text("Remove ${h.name}?") },
                text = { Text("This phone won't use it to wake PCs any more. To also remove this phone from it, use the TV.") },
                confirmButton = {
                    TextButton(onClick = { store.removeHelper(h.id); helpers = store.helpers(); removing = null }) { Text("Remove") }
                },
                dismissButton = { TextButton(onClick = { removing = null }) { Text("Cancel") } },
            )
        }
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun HelpScreen(onBack: () -> Unit) {
        Scaffold(topBar = {
            TopAppBar(
                title = { Text("Help") },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
            )
        }) { pad ->
            LazyColumn(Modifier.padding(pad).fillMaxSize(), contentPadding = PaddingValues(16.dp)) {
                item { SectionTitle("Controls") }
                items(GESTURES) { (icon, a, b) ->
                    ListItem(headlineContent = { Text(a) }, supportingContent = { Text(b) }, leadingContent = { Icon(icon, null) })
                }
                item { SectionTitle("Clipboard and files") }
                items(CLIP_FILES) { t ->
                    ListItem(headlineContent = { Text(t.first) }, supportingContent = { Text(t.second) })
                }
                item { SectionTitle("Waking a sleeping PC") }
                items(WAKE) { t ->
                    ListItem(headlineContent = { Text(t.first) }, supportingContent = { Text(t.second) })
                }
                item { SectionTitle("If something doesn't work") }
                items(TROUBLE) { t ->
                    ListItem(headlineContent = { Text(t.first) }, supportingContent = { Text(t.second) })
                }
            }
        }
    }
}

val GESTURES: List<Triple<ImageVector, String, String>> = listOf(
    Triple(Icons.Default.DragIndicator, "Handle on the right edge", "Tap it for the controls: keyboard, copy, paste, files and more. Drag it up or down to move it"),
    Triple(Icons.Default.PanTool, "Slide one finger", "Moves the cursor, like a laptop trackpad"),
    Triple(Icons.Default.TouchApp, "Tap", "Left click"),
    Triple(Icons.Default.OpenWith, "Double tap, hold and drag", "Drag or select"),
    Triple(Icons.Default.Mouse, "Two-finger tap", "Right click"),
    Triple(Icons.Default.Mouse, "Three-finger tap", "Middle click"),
    Triple(Icons.Default.SwapVert, "Two-finger slide", "Scroll (works while zoomed in too)"),
    Triple(Icons.Default.ZoomIn, "Pinch", "Zoom in or out; the picture follows the cursor"),
    Triple(Icons.Default.Keyboard, "Keyboard and voice typing", "In the controls. Type or use your keyboard's voice microphone, with Copy, Paste, Esc, Ctrl, Alt, arrows and F-keys above the keyboard. It opens by itself when you tap a text box on the PC; the round A in the controls (or Settings) turns that off"),
    Triple(Icons.Default.Mic, "Microphone", "Round mic button at the top of the controls: sends your phone's microphone to the PC for calls, games and chat (tap the green bar at the top to mute)"),
    Triple(Icons.Default.PhoneAndroid, "Hold the phone upright", "The picture fills the screen and follows the pointer: slide anywhere to move it, tap to click, two fingers to scroll. Pinch out to see the whole PC screen"),
)

private val CLIP_FILES = listOf(
    "Copy and paste" to "Text you copy on the PC goes straight to the phone's clipboard. Text you copy on the phone goes to the PC when you connect.",
    "Paste on the PC" to "Open the controls (the handle on the right edge) and tap \"Paste\": what you copied on the phone is pasted where the PC's cursor is. (In a terminal, use the PC's own paste instead.)",
    "Send files to the PC" to "Open the controls and tap \"Send File\". Without connecting: tap \"Send files\" under the PC, or share from any app and pick Homeport. They land in the Homeport folder inside the PC's Downloads.",
    "Get files from the PC" to "While connected, choose \"Send files\" in Homeport on the PC or its tray icon. They land in the Homeport folder inside the phone's Downloads.",
)

private val WAKE = listOf(
    "Wake PC" to "After you've connected to a PC once, hold the PC's icon for 3 seconds to wake it. At home on Wi-Fi the phone wakes it directly.",
    "From anywhere" to "Install Homeport Wake Helper on a device at home that stays on (like an Android or Google TV) and pair it under Settings → Waking your PC.",
    "It doesn't wake" to "The PC must be plugged in with a network cable. Most PCs wake from sleep; some also from shut down. Some need \"Wake on LAN\" turned on in the BIOS.",
)

private val TROUBLE = listOf(
    "\"Screen sharing isn't allowed\"" to "On the PC, open Homeport and click \"Allow screen sharing\" once, then answer KDE's window.",
    "Can't reach the PC" to "The PC must be on and logged in to Desktop Mode, with Homeport showing \"Ready\".",
    "Choppy picture" to "Pick a lower quality under \"Settings\" in the controls while connected, or in Settings on the home screen.",
    "Lost a phone" to "On the PC, open Homeport → Phones and remove it. It's blocked right away.",
)

@Composable
private fun SectionTitle(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 16.dp, top = 20.dp, bottom = 4.dp),
    )
}

@Composable
private fun Locked(onUnlock: () -> Unit) {
    Centered {
        Icon(Icons.Default.Lock, null, Modifier.size(56.dp), tint = MaterialTheme.colorScheme.primary)
        Spacer(Modifier.height(16.dp))
        Text("Homeport is locked", style = MaterialTheme.typography.titleLarge)
        Spacer(Modifier.height(16.dp))
        Button(onClick = onUnlock) { Text("Unlock") }
    }
}

/** Runs `block` every time the screen comes back to the front. */
@Composable
private fun LifecycleResume(block: () -> Unit) {
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = androidx.lifecycle.LifecycleEventObserver { _, e ->
            if (e == androidx.lifecycle.Lifecycle.Event.ON_RESUME) block()
        }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
}
