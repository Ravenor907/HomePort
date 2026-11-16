package app.homeport

import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.appcompat.app.AppCompatActivity
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.HelpOutline
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.homeport.ui.GoodGreen
import app.homeport.ui.HomeportTheme
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private enum class Screen { Home, AddPc, Settings, Help }

class MainActivity : AppCompatActivity() {
    private lateinit var store: Store
    private var unlocked by mutableStateOf(false)
    private var scanned by mutableStateOf<String?>(null)

    private val scan = registerForActivityResult(ScanContract()) { result ->
        result.contents?.let { scanned = it }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        store = Store(this)
        unlocked = !store.appLock
        // A pairing code can also arrive in the launch intent (tests, sharing).
        intent.getStringExtra("pairCode")?.let { scanned = it }
        setContent {
            HomeportTheme {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    if (unlocked) App() else Locked { askUnlock() }
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        if (!unlocked) askUnlock()
    }

    override fun onStop() {
        super.onStop()
        if (store.appLock && !isChangingConfigurations) unlocked = false
    }

    private fun askUnlock() {
        val auth = BiometricManager.Authenticators.BIOMETRIC_WEAK or BiometricManager.Authenticators.DEVICE_CREDENTIAL
        if (BiometricManager.from(this).canAuthenticate(auth) != BiometricManager.BIOMETRIC_SUCCESS) {
            unlocked = true // No lock set up on the phone: nothing to check against.
            return
        }
        BiometricPrompt(this, androidx.core.content.ContextCompat.getMainExecutor(this), object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                unlocked = true
            }
        }).authenticate(
            BiometricPrompt.PromptInfo.Builder()
                .setTitle("Unlock Homeport")
                .setSubtitle("Homeport can control your PC")
                .setAllowedAuthenticators(auth)
                .build(),
        )
    }

    private fun startScan() {
        scan.launch(ScanOptions().apply {
            setDesiredBarcodeFormats(ScanOptions.QR_CODE)
            setPrompt("Point at the code in Homeport on your PC")
            setBeepEnabled(false)
            setOrientationLocked(false)
        })
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME) ?: "${Build.MANUFACTURER} ${Build.MODEL}"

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
        LaunchedEffect(scanned) { if (scanned != null) screen = Screen.AddPc }
        LifecycleResume { refresh() }
        BackHandler(enabled = screen != Screen.Home) { screen = Screen.Home }

        when (screen) {
            Screen.Home -> HomeScreen(
                pcs = pcs,
                onConnect = { connect(it) },
                onAdd = { screen = Screen.AddPc },
                onSettings = { screen = Screen.Settings },
                onHelp = { screen = Screen.Help },
                onRename = { pc, name -> store.renamePc(pc.id, name); refresh() },
                onRemove = { store.removePc(it.id); refresh() },
            )
            Screen.AddPc -> AddPcScreen(
                onBack = { scanned = null; screen = Screen.Home; refresh() },
                onConnect = { pc -> scanned = null; refresh(); screen = Screen.Home; connect(pc) },
            )
            Screen.Settings -> SettingsScreen(onBack = { screen = Screen.Home })
            Screen.Help -> HelpScreen(onBack = { screen = Screen.Home })
        }
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun HomeScreen(
        pcs: List<Pc>,
        onConnect: (Pc) -> Unit,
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
                LargeTopAppBar(
                    title = { Text("Homeport") },
                    actions = {
                        IconButton(onClick = onHelp) { Icon(Icons.AutoMirrored.Filled.HelpOutline, "Help") }
                        IconButton(onClick = onSettings) { Icon(Icons.Default.Settings, "Settings") }
                    },
                )
            },
            floatingActionButton = {
                if (pcs.isNotEmpty()) {
                    ExtendedFloatingActionButton(onClick = onAdd, icon = { Icon(Icons.Default.Add, null) }, text = { Text("Add PC") })
                }
            },
        ) { pad ->
            if (pcs.isEmpty()) {
                Column(
                    Modifier.padding(pad).fillMaxSize().padding(32.dp),
                    verticalArrangement = Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Box(
                        Modifier.size(96.dp).clip(RoundedCornerShape(28.dp)).background(MaterialTheme.colorScheme.primaryContainer),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Default.DesktopWindows, null, Modifier.size(52.dp), tint = MaterialTheme.colorScheme.onPrimaryContainer)
                    }
                    Spacer(Modifier.height(24.dp))
                    Text("Control your PC from here", style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
                    Spacer(Modifier.height(8.dp))
                    Text(
                        "Pair this phone with your SteamOS PC once. After that, tap the PC to see and use its screen from anywhere.",
                        style = MaterialTheme.typography.bodyLarge,
                        textAlign = TextAlign.Center,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(28.dp))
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
                    items(pcs, key = { it.id }) { pc ->
                        PcCard(pc, onClick = { onConnect(pc) }, onRename = { renaming = pc }, onRemove = { removing = pc })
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

    @Composable
    private fun PcCard(pc: Pc, onClick: () -> Unit, onRename: () -> Unit, onRemove: () -> Unit) {
        var menu by remember { mutableStateOf(false) }
        ElevatedCard(onClick = onClick, Modifier.fillMaxWidth()) {
            Row(Modifier.padding(20.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(
                    Modifier.size(56.dp).clip(RoundedCornerShape(16.dp)).background(MaterialTheme.colorScheme.primaryContainer),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Default.DesktopWindows, null, tint = MaterialTheme.colorScheme.onPrimaryContainer)
                }
                Spacer(Modifier.width(16.dp))
                Column(Modifier.weight(1f)) {
                    Text(pc.name, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Medium)
                    Text(
                        if (pc.lastUsed > 0) "Last used " + DateUtils.getRelativeTimeSpanString(pc.lastUsed) else "Tap to connect",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Box {
                    IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, "More") }
                    DropdownMenu(menu, { menu = false }) {
                        DropdownMenuItem(text = { Text("Rename") }, leadingIcon = { Icon(Icons.Default.Edit, null) }, onClick = { menu = false; onRename() })
                        DropdownMenuItem(text = { Text("Remove") }, leadingIcon = { Icon(Icons.Default.DeleteOutline, null) }, onClick = { menu = false; onRemove() })
                    }
                }
            }
        }
    }

    private sealed interface PairState {
        data object Idle : PairState
        data object Working : PairState
        data class Done(val pc: Pc) : PairState
        data class Failed(val reason: String) : PairState
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun AddPcScreen(onBack: () -> Unit, onConnect: (Pc) -> Unit) {
        var state by remember { mutableStateOf<PairState>(PairState.Idle) }
        var typing by remember { mutableStateOf(false) }
        var code by remember { mutableStateOf("") }
        val scope = rememberCoroutineScope()

        fun pair(c: String) {
            state = PairState.Working
            scope.launch {
                state = withContext(Dispatchers.IO) {
                    try {
                        val (id, name) = Core.pair(Core.client(store), c.trim(), deviceName()).split("\n", limit = 2)
                        val pc = Pc(id, name)
                        store.savePc(pc)
                        PairState.Done(pc)
                    } catch (e: Exception) {
                        PairState.Failed(e.message ?: "Something went wrong.")
                    }
                }
            }
        }
        LaunchedEffect(scanned) { scanned?.let { scanned = null; pair(it) } }

        Scaffold(topBar = {
            TopAppBar(
                title = { Text("Add a PC") },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
            )
        }) { pad ->
            Column(Modifier.padding(pad).fillMaxSize().padding(24.dp)) {
                when (val s = state) {
                    PairState.Working -> CenterMessage {
                        CircularProgressIndicator()
                        Spacer(Modifier.height(20.dp))
                        Text("Pairing with your PC…", style = MaterialTheme.typography.titleMedium)
                    }
                    is PairState.Done -> CenterMessage {
                        Box(Modifier.size(80.dp).clip(CircleShape).background(GoodGreen), contentAlignment = Alignment.Center) {
                            Icon(Icons.Default.Check, null, Modifier.size(48.dp), tint = MaterialTheme.colorScheme.surface)
                        }
                        Spacer(Modifier.height(20.dp))
                        Text("Paired with ${s.pc.name}", style = MaterialTheme.typography.headlineSmall)
                        Spacer(Modifier.height(8.dp))
                        Text("You can now connect to it from anywhere.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Spacer(Modifier.height(28.dp))
                        Button(onClick = { onConnect(s.pc) }) { Text("Connect now") }
                        TextButton(onClick = onBack) { Text("Done") }
                    }
                    else -> {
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
                        Text("On your PC", style = MaterialTheme.typography.titleMedium)
                        Spacer(Modifier.height(12.dp))
                        Step(1, "Open Homeport from the app menu, or click its icon in the system tray.")
                        Step(2, "Click \"Pair a phone\". A code appears.")
                        Step(3, "Scan it with this phone.")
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
                                code, { code = it },
                                Modifier.fillMaxWidth(),
                                label = { Text("Pairing code") },
                                placeholder = { Text("homeport1:…") },
                                minLines = 2,
                            )
                            Spacer(Modifier.height(8.dp))
                            FilledTonalButton(onClick = { pair(code) }, enabled = code.startsWith("homeport1:"), modifier = Modifier.fillMaxWidth()) {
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
    private fun SettingsScreen(onBack: () -> Unit) {
        var touch by remember { mutableStateOf(store.touchMode) }
        var speed by remember { mutableFloatStateOf(store.pointerSpeed) }
        var quality by remember { mutableIntStateOf(store.kbps) }
        var lock by remember { mutableStateOf(store.appLock) }
        var latency by remember { mutableStateOf(store.showLatency) }
        val qualities = listOf(
            Triple("Best", 25000, 60), Triple("Balanced", 12000, 60), Triple("Mobile data", 4000, 30), Triple("Weak signal", 1500, 30),
        )
        Scaffold(topBar = {
            TopAppBar(
                title = { Text("Settings") },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
            )
        }) { pad ->
            Column(Modifier.padding(pad).fillMaxSize().padding(horizontal = 8.dp)) {
                SectionTitle("Controls")
                ListItem(
                    headlineContent = { Text("Start in touch mode") },
                    supportingContent = { Text("Off: the screen works like a laptop trackpad (recommended).") },
                    leadingContent = { Icon(Icons.Default.TouchApp, null) },
                    trailingContent = { Switch(touch, { touch = it; store.touchMode = it }) },
                )
                ListItem(
                    headlineContent = { Text("Pointer speed") },
                    supportingContent = {
                        Slider(speed, { speed = it }, valueRange = 0.5f..2.5f, onValueChangeFinished = { store.pointerSpeed = speed })
                    },
                    leadingContent = { Icon(Icons.Default.Mouse, null) },
                )
                SectionTitle("Picture")
                qualities.forEach { (label, kbps, fps) ->
                    ListItem(
                        headlineContent = { Text(label) },
                        supportingContent = { Text("${kbps / 1000.0} Mbit/s · $fps fps".replace(".0 ", " ")) },
                        leadingContent = { RadioButton(quality == kbps, { quality = kbps; store.kbps = kbps; store.fps = fps }) },
                        modifier = Modifier.clickable { quality = kbps; store.kbps = kbps; store.fps = fps },
                    )
                }
                ListItem(
                    headlineContent = { Text("Show connection speed") },
                    leadingContent = { Icon(Icons.Default.Speed, null) },
                    trailingContent = { Switch(latency, { latency = it; store.showLatency = it }) },
                )
                SectionTitle("Security")
                ListItem(
                    headlineContent = { Text("Lock Homeport") },
                    supportingContent = { Text("Ask for your fingerprint, face or screen lock when Homeport opens.") },
                    leadingContent = { Icon(Icons.Default.Lock, null) },
                    trailingContent = { Switch(lock, { lock = it; store.appLock = it }) },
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
                item { SectionTitle("If something doesn't work") }
                items(TROUBLE) { t ->
                    ListItem(headlineContent = { Text(t.first) }, supportingContent = { Text(t.second) })
                }
            }
        }
    }
}

val GESTURES: List<Triple<ImageVector, String, String>> = listOf(
    Triple(Icons.Default.PanTool, "Slide one finger", "Moves the cursor, like a laptop trackpad"),
    Triple(Icons.Default.TouchApp, "Tap", "Left click"),
    Triple(Icons.Default.OpenWith, "Double tap, hold and drag", "Drag or select"),
    Triple(Icons.Default.Mouse, "Two-finger tap", "Right click"),
    Triple(Icons.Default.Mouse, "Three-finger tap", "Middle click"),
    Triple(Icons.Default.SwapVert, "Two-finger slide", "Scroll"),
    Triple(Icons.Default.ZoomIn, "Pinch", "Zoom in; the picture then follows the cursor, and two fingers move it"),
    Triple(Icons.Default.Keyboard, "Keyboard button", "Type, with Esc, Ctrl, Alt, arrows and F-keys above the keyboard"),
)

private val CLIP_FILES = listOf(
    "Copy and paste" to "Text you copy on the PC goes straight to the phone's clipboard. Text you copy on the phone goes to the PC when you connect.",
    "Paste on the PC" to "Tap \"Send\" in the toolbar, then \"Paste phone clipboard\": what you copied on the phone is pasted where the PC's cursor is. (In a terminal, use the PC's own paste instead.)",
    "Send files to the PC" to "Tap \"Send\" in the toolbar, then \"File…\", or share from any app and pick Homeport. They land in the Homeport folder inside the PC's Downloads.",
    "Get files from the PC" to "While connected, choose \"Send files\" in Homeport on the PC or its tray icon. They land in the Homeport folder inside the phone's Downloads.",
)

private val TROUBLE = listOf(
    "\"Screen sharing isn't allowed\"" to "On the PC, open Homeport and click \"Allow screen sharing\" once, then answer KDE's window.",
    "Can't reach the PC" to "The PC must be on and logged in to Desktop Mode, with Homeport showing \"Ready\".",
    "Choppy picture" to "Pick a lower quality from the toolbar while connected, or in Settings.",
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
private fun CenterMessage(content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxSize(),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
        content = content,
    )
}

@Composable
private fun Locked(onUnlock: () -> Unit) {
    CenterMessage {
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
