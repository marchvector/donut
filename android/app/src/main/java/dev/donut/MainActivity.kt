package dev.donut

import androidx.compose.ui.platform.testTag
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.os.Bundle
import androidx.fragment.app.FragmentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import uniffi.donut_ffi.EnrolException
import uniffi.donut_ffi.parseEnrolment

val Accent = Color(0xFFF28CBF)

/**
 * What outlives a configuration change (dark mode, font size, language, a window resize the
 * manifest doesn't claim): the open terminals. Cleared when the activity is finished for good,
 * which ends them instead of leaving mosh/SSH connections running in the background.
 */
class DonutModel : androidx.lifecycle.ViewModel() {
    val sessions = SessionStore()
    override fun onCleared() = sessions.closeAll()
}

class MainActivity : FragmentActivity() {
    private lateinit var lock: AppLock
    private val model by lazy { androidx.lifecycle.ViewModelProvider(this)[DonutModel::class.java] }

    /** A push's tap (route, address) not yet acted on; read once the app is unlocked. */
    private var pushTap by mutableStateOf<Pair<String?, String?>?>(null)

    override fun onStart() { super.onStart(); lock.onStart() }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        takePushTap(intent)
    }

    private fun takePushTap(i: Intent?) {
        if (i?.action == Push.ACTION_TAP) pushTap = i.getStringExtra(Push.EXTRA_ROUTE) to i.getStringExtra(Push.EXTRA_ADDRESS)
    }

    /** Push (#31): Firebase's token, and on Android 13+ the permission to show notifications. */
    private fun startPush() {
        Push.load(applicationContext)
        TestHooks.fcmToken(intent)?.let { Push.storeToken(applicationContext, it) }
        if (!FcmBridge.AVAILABLE) return
        FcmBridge.start(applicationContext)
        if (android.os.Build.VERSION.SDK_INT >= 33 && !TestHooks.noPush(intent) &&
            checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 31)
        }
    }
    override fun onStop() { super.onStop(); lock.onStop() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val store = HostStore(applicationContext, TestHooks.seedHosts(intent))
        // A recreated activity (a configuration change) gets the same sessions back; before, it
        // made new ones and the old terminals ran on where nothing could reach them.
        val sessions = model.sessions
        lock = AppLock(this)
        lock.bypass = TestHooks.noLock(intent)
        FocusPins.load(applicationContext)
        if (TestHooks.clearFocus(intent)) FocusPins.clearForTest()
        startPush()
        // A recreated activity (a configuration change) still holds the tap's intent: act on it once.
        if (savedInstanceState == null) takePushTap(intent)
        // Keep terminals and files out of Recents thumbnails and screenshots (a DEBUG test run may
        // ask for screenshots; a release build always sets it).
        if (!TestHooks.allowScreenshots(intent)) {
            window.setFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE, android.view.WindowManager.LayoutParams.FLAG_SECURE)
        }
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(primary = Accent)) {
                if (lock.locked) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        Button(onClick = { lock.unlock() }) { Text("Unlock donut") }
                    }
                    return@MaterialTheme
                }
                // A pinned agent survives relaunch: open its host (pinned host keys only), which opens focus.
                var openId by rememberSaveable { mutableStateOf(FocusPins.takeLaunchHost()?.takeIf { id -> store.hosts.any { it.id == id && it.pin != null } }) }
                // null = no terminal; "" = shell; else the command (e.g. hc attach t3)
                var terminal by rememberSaveable { mutableStateOf<String?>(null) }
                var browsing by rememberSaveable { mutableStateOf(false) }
                // Every saved host at once (#6); an agent opened from it returns to it.
                var fleet by rememberSaveable { mutableStateOf(false) }
                // The agent whose chat is open over its host (a push's tap).
                var chat by rememberSaveable { mutableStateOf<String?>(null) }
                // Counts taps, so a tap for the chat that is already open still brings it to the front.
                var chatTap by rememberSaveable { mutableStateOf(0) }
                // A push's tap: only a saved, pinned host's id and a valid address open anything,
                // and only once unlocked (this is the unlocked branch).
                LaunchedEffect(pushTap) {
                    val (route, address) = pushTap ?: return@LaunchedEffect
                    pushTap = null
                    val (id, addr) = Push.target(route, address, store.hosts) ?: return@LaunchedEffect
                    fleet = false; browsing = false; terminal = null
                    openId = id; chat = addr; chatTap++
                }
                val current = store.hosts.firstOrNull { it.id == openId }
                // The open host's hc dashboard lives as long as the host is open, not just while its
                // screen shows: a terminal opened from it and closed again comes back to the same
                // live list instead of a new SSH connection and "Connecting…" (and agents announced
                // meanwhile, such as one just started, are still there).
                val hubHost = current?.takeIf { !fleet }
                val hub = hubHost?.let { h -> remember(h.id) { HubController(h) { pin -> store.setPin(h.id, pin) } } }
                LaunchedEffect(hub) { hub?.start() }
                DisposableEffect(hub) {
                    // On a scope of its own: the composition's scopes are cancelled as this runs.
                    onDispose { hub?.let { CoroutineScope(Dispatchers.Main).launch { it.stop() } } }
                }
                // Back in the foreground: a feed whose SSH connection died meanwhile reconnects.
                val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
                DisposableEffect(hub, lifecycle) {
                    val o = androidx.lifecycle.LifecycleEventObserver { _, e -> if (e == androidx.lifecycle.Lifecycle.Event.ON_START) hub?.resume() }
                    lifecycle.addObserver(o)
                    onDispose { lifecycle.removeObserver(o) }
                }
                when {
                    fleet && current == null -> FleetScreen(store, onAttach = { h, cmd -> openId = h.id; terminal = cmd },
                        onBack = { fleet = false })
                    current == null -> HostsScreen(store, onFleet = { fleet = true }) { openId = it.id; chat = null }
                    browsing -> FilesScreen(current) { browsing = false }
                    terminal != null -> {
                        BackHandler { terminal = null; if (fleet) openId = null }
                        val h = current.copy(startCommand = terminal!!.ifEmpty { null })
                        TerminalScreen(sessions, h, onPin = { store.setPin(current.id, it) },
                            onClose = { terminal = null; if (fleet) openId = null })
                    }
                    else -> {
                        BackHandler { openId = null; chat = null }
                        // Keyed by host: a push's tap switches straight from one open host to another,
                        // and none of one host's screen state (an open Changes, Voice or peek of its
                        // agents) may carry over to the next one's hub.
                        if (hub != null) key(current.id) {
                            HostScreen(current, hub, onPin = { store.setPin(current.id, it) },
                                onOpen = { cmd -> terminal = cmd ?: "" }, onFiles = { browsing = true }, onBack = { openId = null; chat = null },
                                chat = chat, chatTap = chatTap, onChatClosed = { chat = null })
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HostsScreen(store: HostStore, onFleet: () -> Unit = {}, onOpen: (Host) -> Unit) {
    val context = LocalContext.current
    var editing by remember { mutableStateOf<Host?>(null) }
    var showKey by remember { mutableStateOf(false) }
    var scanError by remember { mutableStateOf<String?>(null) }

    fun scan() {
        val opts = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(context, opts).startScan().addOnSuccessListener { code ->
            try {
                val e = parseEnrolment(code.rawValue ?: "")
                // Shown in the editor for confirmation; nothing connects until the user saves + taps.
                editing = Host(name = e.host.substringBefore('.'), host = e.host, port = e.port.toInt(),
                    user = e.user, home = e.home, pin = e.pin)
            } catch (e: EnrolException) {
                scanError = describe(e)
            }
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(title = { Text("donut") }, actions = {
                if (store.hosts.isNotEmpty()) TextButton(onClick = onFleet, Modifier.testTag("open-fleet")) { Text("Fleet") }
                IconButton(onClick = { showKey = true }) { Icon(Icons.Default.Key, "This phone's key") }
                IconButton(onClick = ::scan) { Icon(Icons.Default.QrCodeScanner, "Scan QR") }
            })
        },
        floatingActionButton = {
            FloatingActionButton(onClick = { editing = Host(name = "", host = "", user = "") }, Modifier.testTag("hosts.add")) {
                Icon(Icons.Default.Add, "Add host")
            }
        },
    ) { pad ->
        if (store.hosts.isEmpty()) {
            Column(Modifier.padding(pad).fillMaxSize().padding(32.dp), verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally) {
                Text("No hosts", style = MaterialTheme.typography.titleLarge)
                Spacer(Modifier.height(8.dp))
                Text("Scan your host's enrolment QR, or add one by hand. Add this phone's key to the host's authorized_keys first.",
                    style = MaterialTheme.typography.bodyMedium)
            }
        }
        LazyColumn(Modifier.padding(pad)) {
            items(store.hosts, key = { it.id }) { h ->
                ListItem(
                    headlineContent = { Text(h.name) },
                    supportingContent = { Text(h.subtitle, fontFamily = FontFamily.Monospace) },
                    trailingContent = {
                        Row {
                            TextButton(onClick = { editing = h }, Modifier.testTag("host.edit:${h.name}")) { Text("Edit") }
                            IconButton(onClick = { store.remove(h) }, Modifier.testTag("host.delete:${h.name}")) { Icon(Icons.Default.Delete, "Delete ${h.name}") }
                        }
                    },
                    modifier = Modifier.clickable { onOpen(h) },
                )
            }
        }
    }

    editing?.let { h -> HostEditor(h, onDismiss = { editing = null }) { store.upsert(it); editing = null } }
    if (showKey) DeviceKeyDialog { showKey = false }
    scanError?.let { AlertDialog(onDismissRequest = { scanError = null }, confirmButton = {
        TextButton(onClick = { scanError = null }) { Text("OK") } }, text = { Text(it) }) }
}

@Composable
fun HostEditor(initial: Host, onDismiss: () -> Unit, onSave: (Host) -> Unit) {
    var h by remember { mutableStateOf(initial) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (initial.name.isEmpty()) "New host" else initial.name) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(h.name, { h = h.copy(name = it) }, Modifier.testTag("host.name"), label = { Text("Name") })
                OutlinedTextField(h.host, { h = h.copy(host = it.trim()) }, Modifier.testTag("host.host"), label = { Text("Host") })
                OutlinedTextField(h.port.toString(), { v -> v.toIntOrNull()?.let { h = h.copy(port = it) } },
                    Modifier.testTag("host.port"), label = { Text("Port") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
                OutlinedTextField(h.user, { h = h.copy(user = it.trim()) }, Modifier.testTag("host.user"), label = { Text("User") })
                OutlinedTextField(h.startCommand ?: "", { h = h.copy(startCommand = it.ifEmpty { null }) },
                    label = { Text("Start command (e.g. hc)") })
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Use mosh", Modifier.weight(1f))
                    Switch(checked = h.useMosh, onCheckedChange = { h = h.copy(useMosh = it) }, Modifier.testTag("host.mosh"))
                }
                Text(h.pin ?: "Host key not pinned; you'll confirm it on first connect.",
                    fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = {
            TextButton(enabled = h.host.isNotEmpty() && h.user.isNotEmpty(), modifier = Modifier.testTag("host.save"),
                onClick = { onSave(if (h.name.isEmpty()) h.copy(name = h.host) else h) }) { Text("Save") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
fun DeviceKeyDialog(onDismiss: () -> Unit) {
    val context = LocalContext.current
    val signer = remember { runCatching { KeystoreSigner.loadOrCreate() }.getOrNull() }
    val line = signer?.publicKeyOpenssh() ?: "Key unavailable"
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (signer?.strongBox == true) "StrongBox key" else "Keystore key") },
        text = {
            Column {
                Text(line, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                Spacer(Modifier.height(8.dp))
                Text("Append this line to ~/.ssh/authorized_keys on each host. The private key never leaves this phone.")
            }
        },
        confirmButton = {
            TextButton(onClick = {
                context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("ssh key", line))
            }) { Text("Copy") }
        },
        dismissButton = {
            TextButton(onClick = {
                context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain")
                    .putExtra(Intent.EXTRA_TEXT, line), null))
            }) { Text("Share") }
        },
    )
}
