package dev.donut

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
import uniffi.donut_ffi.EnrolException
import uniffi.donut_ffi.parseEnrolment

val Accent = Color(0xFFF28CBF)

class MainActivity : FragmentActivity() {
    private lateinit var lock: AppLock

    override fun onStart() { super.onStart(); lock.onStart() }
    override fun onStop() { super.onStop(); lock.onStop() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val store = HostStore(applicationContext)
        val sessions = SessionStore()
        lock = AppLock(this)
        FocusPins.load(applicationContext)
        // Keep terminals and files out of Recents thumbnails and screenshots.
        window.setFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE, android.view.WindowManager.LayoutParams.FLAG_SECURE)
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(primary = Accent)) {
                if (lock.locked) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        Button(onClick = { lock.unlock() }) { Text("Unlock donut") }
                    }
                    return@MaterialTheme
                }
                // A pinned agent survives relaunch: open its host (pinned host keys only), which opens focus.
                var openId by remember { mutableStateOf(FocusPins.takeLaunchHost()?.takeIf { id -> store.hosts.any { it.id == id && it.pin != null } }) }
                // null = no terminal; "" = shell; else the command (e.g. hc attach t3)
                var terminal by remember { mutableStateOf<String?>(null) }
                var browsing by remember { mutableStateOf(false) }
                // Every saved host at once (#6); an agent opened from it returns to it.
                var fleet by remember { mutableStateOf(false) }
                val current = store.hosts.firstOrNull { it.id == openId }
                when {
                    fleet && current == null -> FleetScreen(store, onAttach = { h, cmd -> openId = h.id; terminal = cmd },
                        onBack = { fleet = false })
                    current == null -> HostsScreen(store, onFleet = { fleet = true }) { openId = it.id }
                    browsing -> FilesScreen(current) { browsing = false }
                    terminal != null -> {
                        BackHandler { terminal = null; if (fleet) openId = null }
                        val h = current.copy(startCommand = terminal!!.ifEmpty { null })
                        TerminalScreen(sessions, h, onPin = { store.setPin(current.id, it) },
                            onClose = { terminal = null; if (fleet) openId = null })
                    }
                    else -> {
                        BackHandler { openId = null }
                        HostScreen(current, onPin = { store.setPin(current.id, it) },
                            onOpen = { cmd -> terminal = cmd ?: "" }, onFiles = { browsing = true }, onBack = { openId = null })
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
                scanError = e.message
            }
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(title = { Text("donut") }, actions = {
                if (store.hosts.isNotEmpty()) TextButton(onClick = onFleet) { Text("Fleet") }
                IconButton(onClick = { showKey = true }) { Icon(Icons.Default.Key, "This phone's key") }
                IconButton(onClick = ::scan) { Icon(Icons.Default.QrCodeScanner, "Scan QR") }
            })
        },
        floatingActionButton = {
            FloatingActionButton(onClick = { editing = Host(name = "", host = "", user = "") }) {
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
                            TextButton(onClick = { editing = h }) { Text("Edit") }
                            IconButton(onClick = { store.remove(h) }) { Icon(Icons.Default.Delete, "Delete") }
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
                OutlinedTextField(h.name, { h = h.copy(name = it) }, label = { Text("Name") })
                OutlinedTextField(h.host, { h = h.copy(host = it.trim()) }, label = { Text("Host") })
                OutlinedTextField(h.port.toString(), { v -> v.toIntOrNull()?.let { h = h.copy(port = it) } },
                    label = { Text("Port") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
                OutlinedTextField(h.user, { h = h.copy(user = it.trim()) }, label = { Text("User") })
                OutlinedTextField(h.startCommand ?: "", { h = h.copy(startCommand = it.ifEmpty { null }) },
                    label = { Text("Start command (e.g. hc)") })
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Use mosh", Modifier.weight(1f))
                    Switch(checked = h.useMosh, onCheckedChange = { h = h.copy(useMosh = it) })
                }
                Text(h.pin ?: "Host key not pinned; you'll confirm it on first connect.",
                    fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = {
            TextButton(enabled = h.host.isNotEmpty() && h.user.isNotEmpty(),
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
