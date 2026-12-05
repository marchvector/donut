package dev.donut

import android.content.Context
import android.os.Bundle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.clickable
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity
import java.security.SecureRandom
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.donut_ffi.AgentRow
import uniffi.donut_ffi.DonutException
import uniffi.donut_ffi.RemoteFiles
import uniffi.donut_ffi.pathJoin
import uniffi.donut_ffi.replyRefusedAsBlocked

/**
 * The share target (#36): text, a URL or images from any app, to one agent. Pick a host and an
 * agent; text lands in a compose field to edit, images go up over SFTP to a fresh temp folder on
 * the host (~/.cache/donut-share/<stamp>/) and are referenced by path in the message. Behind the
 * app lock like MainActivity: nothing shared and no host shows until it's unlocked.
 */
class ShareActivity : FragmentActivity() {
    private lateinit var lock: AppLock

    override fun onStart() { super.onStart(); lock.onStart() }
    override fun onStop() { super.onStop(); lock.onStop() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // donut is always dark: keep the system bars' icons light whatever the system theme,
        // or the clock and battery vanish on the dark background in light mode.
        enableEdgeToEdge(
            statusBarStyle = androidx.activity.SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
            navigationBarStyle = androidx.activity.SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
        )
        lock = AppLock(this)
        lock.forceSecure = TestHooks.testLocked(intent)
        lock.bypass = TestHooks.noLock(intent)
        if (!TestHooks.allowScreenshots(intent)) {
            window.setFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE, android.view.WindowManager.LayoutParams.FLAG_SECURE)
        }
        val store = HostStore(applicationContext, TestHooks.seedHosts(intent))
        val payload = SharePayload.from(intent, this)
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(primary = Accent)) {
                Surface(Modifier.fillMaxSize()) {
                    if (lock.locked) {
                        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                            Button(onClick = { lock.unlock() }, Modifier.testTag("share.unlock")) { Text("Unlock donut") }
                        }
                    } else ShareScreen(store, payload, onDone = { finish() })
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareScreen(store: HostStore, payload: SharePayload, onDone: () -> Unit) {
    var hostId by rememberSaveable { mutableStateOf<String?>(null) }
    var agent by remember { mutableStateOf<AgentRow?>(null) }
    val host = store.hosts.firstOrNull { it.id == hostId }

    Scaffold(topBar = {
        TopAppBar(title = { Text("Send to an agent", maxLines = 1) },
            navigationIcon = { TextButton(onClick = onDone, Modifier.testTag("share.cancel")) { Text("Cancel") } })
    }) { pad ->
        Column(Modifier.padding(pad).fillMaxSize().imePadding()) {
            Text(payload.summary.ifEmpty { "Nothing to share" }, Modifier.padding(16.dp, 4.dp).testTag("share.summary"),
                style = MaterialTheme.typography.labelLarge)
            when {
                payload.isEmpty -> Text("donut can send text, links and images to an agent. This share had none it could use.",
                    Modifier.padding(16.dp))
                host == null -> HostPicker(store) { hostId = it.id; agent = null }
                else -> {
                    val hub = remember(host.id) { HubController(host) { pin -> store.setPin(host.id, pin) } }
                    LaunchedEffect(hub) { hub.start() }
                    DisposableEffect(hub) {
                        // Its own scope: the composition's is cancelled as this runs.
                        onDispose { CoroutineScope(Dispatchers.Main).launch { hub.stop() } }
                    }
                    // Uploaded once per host, whichever agent the message then goes to.
                    val uploads = remember(host.id) { mutableStateOf<List<String>?>(if (payload.images.isEmpty()) emptyList() else null) }
                    val a = agent
                    if (a == null) {
                        BackHandler { hostId = null }
                        AgentPicker(host, hub) { agent = it }
                    } else {
                        BackHandler { agent = null }
                        ShareCompose(hub, a, payload, uploads, onDone)
                    }
                }
            }
        }
    }
}

@Composable
private fun HostPicker(store: HostStore, onPick: (Host) -> Unit) {
    if (store.hosts.isEmpty()) {
        Text("No hosts yet. Add one in donut first.", Modifier.padding(16.dp))
        return
    }
    Text("Host", Modifier.padding(16.dp, 12.dp, 16.dp, 4.dp), style = MaterialTheme.typography.titleSmall)
    LazyColumn {
        items(store.hosts, key = { it.id }) { h ->
            ListItem(headlineContent = { Text(h.name) },
                supportingContent = { Text(h.subtitle, fontFamily = FontFamily.Monospace) },
                modifier = Modifier.testTag("share.host:${h.name}").clickable { onPick(h) })
        }
    }
}

@Composable
private fun AgentPicker(host: Host, hub: HubController, onPick: (AgentRow) -> Unit) {
    val scope = rememberCoroutineScope()
    Text(host.name, Modifier.padding(16.dp, 12.dp, 16.dp, 4.dp), style = MaterialTheme.typography.titleSmall)
    when (val p = hub.phase) {
        HubPhase.Connecting -> Text("Connecting…", Modifier.padding(16.dp))
        is HubPhase.ConfirmPin -> Column(Modifier.padding(16.dp)) {
            Text("First connection to ${host.host}", style = MaterialTheme.typography.titleMedium)
            Text(p.fingerprint, fontFamily = FontFamily.Monospace)
            Button(onClick = { scope.launch { hub.trust(p.fingerprint) } }) { Text("Trust and connect") }
        }
        is HubPhase.Failed -> Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(p.why, Modifier.weight(1f))
            TextButton(onClick = { scope.launch { hub.start() } }) { Text("Retry") }
        }
        is HubPhase.NoHc -> Text("No herdr on this host (${p.why}), so there's no agent to send to.", Modifier.padding(16.dp))
        HubPhase.Live -> {
            val agents = hub.agents.filter { it.state != "finished" }
            if (agents.isEmpty()) Text("No agents running on this host.", Modifier.padding(16.dp))
            LazyColumn {
                items(agents, key = { it.address }) { a ->
                    ListItem(headlineContent = { Text(a.name) },
                        supportingContent = { Text(if (a.blocked) "Needs you" else a.state) },
                        modifier = Modifier.testTag("share.agent:${a.name}").clickable { onPick(a) })
                }
            }
        }
    }
}

@Composable
private fun ShareCompose(hub: HubController, agent: AgentRow, payload: SharePayload, uploads: MutableState<List<String>?>, onDone: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var progress by remember { mutableStateOf<String?>(null) }
    var uploadError by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    var draft by remember(agent.address) { mutableStateOf<String?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var forceText by remember { mutableStateOf<String?>(null) }
    var sent by remember { mutableStateOf(false) }
    var textCut by remember { mutableStateOf(false) }

    LaunchedEffect(attempt) {
        if (uploads.value != null) return@LaunchedEffect
        uploadError = null
        try {
            uploads.value = uploadShared(context, hub, payload.images) { progress = it }
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            uploadError = describe(e)
        } finally { progress = null }
    }
    val paths = uploads.value
    LaunchedEffect(paths) {
        if (paths != null && draft == null) {
            // The paths come out of the text's 8 KB: hc refuses a longer message outright.
            val made = SharePayload.compose(payload.text, paths)
            draft = made.text; textCut = made.cut
        }
    }

    fun send(text: String, force: Boolean) {
        scope.launch {
            busy = true
            try {
                hub.sendReply(agent.address, text, force)
                note = null; sent = true
            } catch (e: DonutException.Network) {
                note = e.detail
                // Only hc's "it's blocked" refusal can be forced past; too long, a dropped
                // connection or another refusal would fail the same way when forced.
                if (!force && replyRefusedAsBlocked(e.detail)) forceText = text
            } catch (e: Exception) {
                note = describe(e)
            } finally { busy = false }
        }
    }

    // Scrolls: with the keyboard up (adjustResize) a long draft pushed Send off the bottom, where
    // nothing could reach it.
    Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
        Text("To ${agent.name}", style = MaterialTheme.typography.titleSmall)
        Spacer(Modifier.height(8.dp))
        if (sent) {
            Text("Sent to ${agent.name}", Modifier.testTag("share.sent"))
            Spacer(Modifier.height(12.dp))
            Button(onClick = onDone, Modifier.testTag("share.done")) { Text("Done") }
            return@Column
        }
        progress?.let { Text(it, Modifier.testTag("share.progress")) }
        uploadError?.let { e ->
            Text("Upload failed: $e", color = Color(0xFFFFA500))
            TextButton(onClick = { attempt++ }) { Text("Retry") }
        }
        if (payload.trimmed || textCut) Text("The shared text was cut to fit one message (${SharePayload.MAX_TEXT_BYTES / 1024} KB with the image paths).",
            Modifier.testTag("share.cut"), style = MaterialTheme.typography.bodySmall, color = Color(0xFFFFA500))
        val d = draft
        if (d != null) {
            val bytes = SharePayload.utf8Len(d)
            val over = bytes > SharePayload.MAX_TEXT_BYTES
            OutlinedTextField(d, { new ->
                    // A message hc would refuse is never typed or pasted in: the edit is held back.
                    if (SharePayload.utf8Len(new) <= SharePayload.MAX_TEXT_BYTES || new.length < d.length) draft = new
                    else note = "That would be over ${SharePayload.MAX_TEXT_BYTES} bytes, more than one message can carry."
                }, Modifier.fillMaxWidth().heightIn(min = 140.dp, max = 320.dp).testTag("share.text"),
                placeholder = { Text("Message for ${agent.name}…") },
                supportingText = {
                    Text("$bytes / ${SharePayload.MAX_TEXT_BYTES} bytes", Modifier.testTag("share.bytes"),
                        color = if (over) Color(0xFFFFA500) else Color.Unspecified)
                })
            note?.let { Text(it, Modifier.padding(top = 6.dp), color = Color(0xFFFFA500), style = MaterialTheme.typography.bodySmall) }
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.End) {
                Button(enabled = !busy && d.isNotBlank() && !over, onClick = { send(d, false) }, modifier = Modifier.testTag("share.send")) {
                    Text(if (busy) "…" else "Send")
                }
            }
        }
    }

    forceText?.let { t ->
        AlertDialog(
            onDismissRequest = { forceText = null },
            title = { Text("Send anyway?") },
            text = { Text("It's waiting on a question. What you send may answer it.") },
            confirmButton = { TextButton(onClick = { forceText = null; send(t, true) }, Modifier.testTag("share.force")) { Text("Send anyway") } },
            dismissButton = { TextButton(onClick = { forceText = null }) { Text("Cancel") } },
        )
    }
}

/**
 * Upload the shared images into a new folder under ~/.cache/donut-share on the host, over the
 * dashboard's SSH connection, and return their paths. The folder's name is fresh and random, and
 * must not exist yet: a file never lands where something else already was.
 */
private suspend fun uploadShared(context: Context, hub: HubController, images: List<SharedImage>, progress: (String) -> Unit): List<String> {
    if (images.isEmpty()) return emptyList()
    progress("Uploading…")
    val files = hub.openFiles()
    val home = files.home()
    var dir = home
    for (part in listOf(".cache", "donut-share")) {
        dir = pathJoin(dir, part)
        ensureDir(files, dir)
    }
    val rand = ByteArray(4).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
    dir = pathJoin(dir, SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date()) + "-" + rand)
    files.mkdir(dir)
    return images.mapIndexed { i, img ->
        progress("Uploading ${i + 1} of ${images.size}…")
        val bytes = withContext(Dispatchers.IO) { SharePayload.readBounded(context.contentResolver, img.uri) }
        val path = pathJoin(dir, img.name)
        files.write(path, bytes)
        path
    }
}

/** A folder that may already be there (a folder, not a file). */
private suspend fun ensureDir(files: RemoteFiles, path: String) {
    try { files.mkdir(path) } catch (e: Exception) {
        if (e is kotlinx.coroutines.CancellationException) throw e
        val st = runCatching { files.stat(path) }.getOrNull()
        if (st?.isDir != true) throw e
    }
}
