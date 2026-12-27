package app.homeport

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.appcompat.app.AppCompatActivity
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.IntentCompat
import app.homeport.ui.HomeportTheme

/** Homeport in Android's Share menu: sends the shared files to a paired PC. */
class ShareActivity : AppCompatActivity() {
    private sealed interface State {
        data object Locked : State
        data object Choose : State
        data class Sending(val pc: String, val name: String, val pct: Int, val index: Int, val total: Int) : State
        data class Done(val text: String) : State
        data class Failed(val text: String) : State
    }

    private lateinit var store: Store
    private var state by mutableStateOf<State>(State.Choose)
    private var uris: List<Uri> = emptyList()

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        store = Store(this)
        uris = sharedFiles(intent)
        setContent {
            HomeportTheme {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) { Screen() }
            }
        }
        if (savedInstanceState != null) return
        when {
            uris.isEmpty() -> state = State.Failed("Homeport can only send files. Share a photo, video or document instead.")
            store.pcs().isEmpty() -> state = State.Failed("Pair this phone with your PC in Homeport first.")
            store.appLock -> { state = State.Locked; askUnlock() }
            else -> start()
        }
    }

    private fun sharedFiles(i: Intent): List<Uri> = when (i.action) {
        Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(i, Intent.EXTRA_STREAM, Uri::class.java))
        Intent.ACTION_SEND_MULTIPLE ->
            IntentCompat.getParcelableArrayListExtra(i, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
        else -> emptyList()
    }

    private fun askUnlock() {
        if (!canBiometric(this)) {
            start() // No lock set up on the phone: nothing to check against.
            return
        }
        promptBiometric(this, "Unlock Homeport", "Send files to your PC") { if (it) start() }
    }

    /** One PC: send right away. Several: let the person choose. */
    private fun start() {
        val pcs = store.pcs()
        if (pcs.size == 1) send(pcs[0]) else state = State.Choose
    }

    private fun send(pc: Pc) {
        store.markUsed(pc.id)
        state = State.Sending(pc.name, "", 0, 1, uris.size)
        // The service sends them on a connection of its own: they finish even when this screen is left.
        batch = TransferService.send(applicationContext, pc.id, pc.name, uris, watched = true)
        TransferBoard.observe(follow)
        this.pc = pc
        follow()
    }

    private var batch: Batch? = null
    private var pc: Pc? = null

    /** Shows how the files are doing, as the service sees it. */
    private val follow: () -> Unit = { runOnUiThread(::show) }

    private fun show() {
        val b = batch ?: return
        val to = pc?.name ?: return
        if (state !is State.Sending) return
        if (!b.over) {
            val now = TransferBoard.list().firstOrNull { it.batch === b } ?: return
            state = State.Sending(to, now.name, now.percent, b.total - now.more, b.total)
            return
        }
        TransferBoard.stopObserving(follow)
        val sent = b.sent.size
        val what = if (sent == 1) "1 file" else "$sent files"
        state = when {
            b.troubles.isNotEmpty() -> State.Failed((if (sent > 0) "Sent $what to $to. These didn't go:\n" else "") + b.troubles.joinToString("\n"))
            b.cancelled -> State.Failed(TransferWords.cancelled(sent, b.total))
            else -> State.Done("Sent $what to $to. Look in Downloads/Homeport on the PC.")
        }
    }

    override fun onStart() {
        super.onStart()
        batch?.watched = true
    }

    /** Gone from the screen: from now on the service says how it went. */
    override fun onStop() {
        batch?.watched = false
        super.onStop()
    }

    override fun onDestroy() {
        TransferBoard.stopObserving(follow)
        super.onDestroy()
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun Screen() {
        Scaffold(topBar = { TopAppBar(title = { Text("Send to PC") }) }) { pad ->
            Box(Modifier.padding(pad).fillMaxSize().padding(24.dp)) {
                when (val st = state) {
                    State.Locked -> Message(Icons.Default.Lock, "Homeport is locked", "Unlock") { askUnlock() }
                    State.Choose -> Column {
                        val n = uris.size
                        Text(if (n == 1) "Send 1 file to:" else "Send $n files to:", style = MaterialTheme.typography.titleMedium)
                        Spacer(Modifier.height(8.dp))
                        LazyColumn {
                            items(store.pcs().sortedByDescending { it.lastUsed }) { pc ->
                                ListItem(
                                    headlineContent = { Text(pc.name) },
                                    leadingContent = { Icon(Icons.Default.DesktopWindows, null) },
                                    modifier = Modifier.clickable { send(pc) },
                                )
                            }
                        }
                    }
                    is State.Sending -> Column(
                        Modifier.fillMaxSize(),
                        verticalArrangement = Arrangement.Center,
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text("Sending to ${st.pc}…", style = MaterialTheme.typography.titleLarge)
                        Spacer(Modifier.height(16.dp))
                        LinearProgressIndicator(progress = { st.pct / 100f }, modifier = Modifier.fillMaxWidth())
                        Spacer(Modifier.height(8.dp))
                        if (st.name.isNotEmpty()) {
                            Text("File ${st.index} of ${st.total}: ${st.name}", textAlign = TextAlign.Center)
                        }
                        Spacer(Modifier.height(16.dp))
                        Text("You can leave this screen, the files keep going.", textAlign = TextAlign.Center)
                    }
                    is State.Done -> Message(Icons.Default.CheckCircle, st.text, "Done") { finish() }
                    is State.Failed -> Message(Icons.Default.ErrorOutline, st.text, "Close") { finish() }
                }
            }
        }
    }

    @Composable
    private fun Message(icon: androidx.compose.ui.graphics.vector.ImageVector, text: String, button: String, onClick: () -> Unit) {
        Column(
            Modifier.fillMaxSize(),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(icon, null, Modifier.size(56.dp), tint = MaterialTheme.colorScheme.primary)
            Spacer(Modifier.height(16.dp))
            Text(text, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
            Spacer(Modifier.height(24.dp))
            Button(onClick = onClick) { Text(button) }
        }
    }
}
