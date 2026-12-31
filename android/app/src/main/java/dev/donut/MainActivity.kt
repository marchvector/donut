package dev.donut

import androidx.compose.ui.platform.testTag
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.KeyEvent
import android.view.KeyboardShortcutGroup
import android.view.KeyboardShortcutInfo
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
import androidx.compose.ui.platform.LocalConfiguration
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
import uniffi.donut_ffi.attachCommand
import uniffi.donut_ffi.parseEnrolment

val Accent = Color(0xFFF28CBF)

private const val HELD_LINK = "donut.heldLink"

/**
 * What outlives a configuration change (dark mode, font size, language, a fold or window resize the
 * manifest doesn't claim): the open terminals and the window's navigation. Cleared when the activity
 * is finished for good, which ends them instead of leaving mosh/SSH connections running in the
 * background.
 */
class DonutModel(handle: androidx.lifecycle.SavedStateHandle) : androidx.lifecycle.ViewModel() {
    val sessions = SessionStore()
    val window = WindowModel(handle, sessions)
    override fun onCleared() = sessions.closeAll()
}

class MainActivity : FragmentActivity() {
    private lateinit var lock: AppLock
    private val model by lazy { androidx.lifecycle.ViewModelProvider(this)[DonutModel::class.java] }
    private lateinit var store: HostStore
    /** A `donut://` link that came in and hasn't been handed to the UI yet (see onResume). */
    private var incoming: DeepLink? = null
    /**
     * A link waiting to be opened: the UI opens it once unlocked, so nothing a link asks for
     * opens behind the lock (iOS WindowModel.go / applyPending).
     */
    private var pending by mutableStateOf<DeepLink?>(null)
    /**
     * An agent's chat to open (a push's tap #31, or ChatRoute #32), held until the app is
     * unlocked; validated against the saved, pinned hosts as it arrives.
     */
    private var pendingChat by mutableStateOf<ChatRoute.Target?>(null)

    override fun onStart() { super.onStart(); lock.onStart() }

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

    // Handed over only now, after onStart has decided whether to lock again (60 s away): a link
    // that brings the app back is read in onNewIntent, before that check, and would otherwise
    // be in front of an app that is about to lock.
    override fun onResume() {
        super.onResume()
        incoming?.let { pending = it; incoming = null }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Not setIntent: the link or tap is taken here, once; the launch intent stays the activity's
        // own (a recreate must not replay a tap, and the test runner tracks the activity by it).
        receive(intent)
        ChatRoute.from(intent, store.hosts)?.let { pendingChat = it }
    }

    /**
     * A link from outside: parsed and checked now, against the saved hosts; anything else is dropped.
     * An intent Recents replays is not a link anyone tapped: reopening donut from Recents after
     * leaving it with Back starts a new activity with the task's original intent (the old link)
     * and no saved state, so without this an old shell or agent link would connect again.
     */
    private fun receive(intent: Intent?) {
        if (intent?.action != Intent.ACTION_VIEW) return
        if ((intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return
        intent.data?.let { parseRoute(it, store.hosts) }?.let { incoming = it }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        // A link still held behind the lock survives a recreate (the intent itself is not
        // replayed: a recreated activity would otherwise open its launch link a second time).
        (incoming ?: pending)?.let { outState.putString(HELD_LINK, it.toUri()) }
    }

    /**
     * Hardware-keyboard commands (ios/Donut/Window/DonutCommands.swift) come here before the
     * terminal sees the key; anything else goes on to it. The key's release is swallowed with it.
     */
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (::lock.isInitialized && !lock.locked && (event.action == KeyEvent.ACTION_DOWN || event.action == KeyEvent.ACTION_UP)) {
            Shortcut.of(event)?.let { c ->
                if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) model.window.run(c)
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    /** Meta+/ (the keyboard shortcuts helper) lists them, as holding ⌘ does on an iPad. */
    override fun onProvideKeyboardShortcuts(data: MutableList<KeyboardShortcutGroup>, menu: android.view.Menu?, deviceId: Int) {
        super.onProvideKeyboardShortcuts(data, menu, deviceId)
        data += KeyboardShortcutGroup("Session", Shortcut.listed.map { (label, key, mods) -> KeyboardShortcutInfo(label, key, mods) })
    }

    /**
     * Memory pressure keeps every session, as a memory warning does on iOS: the open terminals
     * and the host's feed are what the user is looking at, and dropping one would lose its
     * screen. Nothing here holds a cache worth more than that. The DEBUG probe lets the
     * memory-pressure test prove the trim arrived.
     */
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        TestHooks.trimmed(level)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // donut is always dark: keep the system bars' icons light whatever the system theme,
        // or the clock and battery vanish on the dark background in light mode.
        enableEdgeToEdge(
            statusBarStyle = androidx.activity.SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
            navigationBarStyle = androidx.activity.SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
        )
        store = HostStore(applicationContext, TestHooks.seedHosts(intent))
        // A recreated activity (a configuration change) has already taken its launch intent's chat.
        if (savedInstanceState == null) pendingChat = ChatRoute.from(intent, store.hosts)
        // A recreated activity (a configuration change) gets the same sessions and navigation back;
        // before, it made new ones and the old terminals ran on where nothing could reach them.
        val w = model.window
        val qrPaste = TestHooks.qrPaste(intent)
        lock = AppLock(this)
        lock.manual = TestHooks.manualLock(intent)
        lock.bypass = TestHooks.noLock(intent) && !lock.manual
        w.hosts = store
        w.isLocked = { lock.locked }
        if (savedInstanceState == null) receive(intent)
        else savedInstanceState.getString(HELD_LINK)?.let { parseRoute(Uri.parse(it), store.hosts) }?.let { incoming = it }
        FocusPins.load(applicationContext)
        if (TestHooks.clearFocus(intent)) FocusPins.clearForTest()
        startPush()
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
                if (!w.started) {
                    w.started = true
                    FocusPins.takeLaunchHost()?.takeIf { id -> store.hosts.any { it.id == id && it.pin != null } }?.let { w.openId = it }
                }
                // Only reached unlocked (the lock screen returns above), so a held link opens now.
                LaunchedEffect(pending) {
                    val l = pending ?: return@LaunchedEffect
                    pending = null
                    w.openLink(l)
                }
                // A push's tap or ChatRoute: already checked (a saved, pinned host and a valid address)
                // and opened only now, unlocked (this is the unlocked branch).
                LaunchedEffect(pendingChat) {
                    val t = pendingChat ?: return@LaunchedEffect
                    pendingChat = null
                    if (store.hosts.any { it.id == t.hostId && it.pin != null }) w.openChat(t.hostId, t.address)
                }
                val current = store.hosts.firstOrNull { it.id == w.openId }
                // The open host's hc dashboard lives as long as the host is open, not just while its
                // screen shows: a terminal opened from it and closed again comes back to the same
                // live list instead of a new SSH connection and "Connecting…" (and agents announced
                // meanwhile, such as one just started, are still there). It sits above the layout,
                // so a fold or a resize between one pane and two keeps it too.
                val hubHost = current?.takeIf { !w.fleet }
                // The host's modules (#71): settings, probe facts, availability. Every SSH connection
                // the feed makes is probed.
                val mods = hubHost?.let { h -> remember(h.id) { dev.donut.modules.ModulesController(h, store) } }
                DisposableEffect(mods) { onDispose { mods?.stop() } }
                val hub = hubHost?.let { h ->
                    remember(h.id) { HubController(h) { pin -> store.setPin(h.id, pin) }.apply { onConnected = { s -> mods?.connected(s) } } }
                }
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
                val screens = rememberScreens(w, store, current, qrPaste)
                // The space the layout really gets, not the configuration's: while a fold or a resize
                // is under way the two can disagree for a frame, and two panes in a phone's width
                // left the detail pane a negative width (a crash measuring its rows).
                androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxSize()) {
                    if (isWide(maxWidth.value.toInt(), maxHeight.value.toInt())) TwoPanes(w, current, hub, mods, screens)
                    else OnePane(w, current, hub, mods, screens)
                }
                if (w.paletteOpen) CommandPalette(w, store, hub, hubHost?.id) { w.paletteOpen = false }
            }
        }
    }
}

/**
 * The screens that remember things (an open Port forwards with its SSH and forwards, Voice, Peek or
 * Chat over the host, the files' connection, folder and an unsaved edit, the fleet's feeds, a host
 * being edited), each made once above the layout. One pane or two place them, and a fold, an
 * unfold, a resize across the two-pane line or a terminal opening beside the host moves a screen
 * from one place to another; as movable content it keeps its state on the way instead of being
 * torn down and built again. Each is placed at most once per layout. The host's and the files'
 * start over for another host, as a screen for a new host would.
 */
private class Screens(
    val hosts: @Composable (selected: String?) -> Unit,
    val host: @Composable (Host, HubController) -> Unit,
    val files: @Composable (Host) -> Unit,
    val fleet: @Composable (onBack: () -> Unit) -> Unit,
    val chat: @Composable (Host, HubController, address: String) -> Unit,
)

@Composable
private fun rememberScreens(w: WindowModel, store: HostStore, current: Host?, qrPaste: Boolean): Screens {
    val hosts = remember(store) {
        movableContentOf { selected: String? -> HostsScreen(store, selected = selected, qrPaste = qrPaste, onFleet = { w.openFleet() }) { w.openHost(it.id) } }
    }
    val host = remember(current?.id) {
        movableContentOf { h: Host, hub: HubController ->
            HostScreen(h, hub, onPin = { store.setPin(h.id, it) }, onOpen = { cmd -> w.openTerminal(h, cmd) },
                onFiles = { w.browsing = true }, onChat = { w.chat = it }, onBack = { w.closeHost() },
                entry = w.hostEntry, onEntryTaken = { w.hostEntry = null })
        }
    }
    val files = remember(current?.id) { movableContentOf { h: Host -> FilesScreen(h) { w.browsing = false } } }
    val fleet = remember(store) {
        movableContentOf { onBack: () -> Unit -> FleetScreen(store, onAttach = { h, cmd -> w.openTerminal(h, cmd) }, onBack = onBack) }
    }
    // Made afresh for another host, agent or tap (a tap or link starts the chat over, its Changes
    // or Voice closed); a fold or a move between panes keeps it.
    val chat = remember(current?.id, w.chat, w.chatTap) {
        movableContentOf { h: Host, hub: HubController, address: String ->
            ChatScreen(h, hub, address, onOpen = { cmd -> w.openTerminal(h, cmd) },
                onPin = { store.setPin(h.id, it) }, onBack = { w.chat = null })
        }
    }
    return remember(hosts, host, files, fleet, chat) { Screens(hosts, host, files, fleet, chat) }
}

/** A phone (or a narrow window): one screen at a time. */
@Composable
private fun OnePane(w: WindowModel, current: Host?, hub: HubController?, mods: dev.donut.modules.ModulesController?, screens: Screens) {
    when {
        w.fleet && current == null -> screens.fleet { w.fleet = false }
        current == null -> screens.hosts(null)
        w.browsing -> screens.files(current)
        w.terminal != null -> {
            BackHandler { w.closeTerminal() }
            TerminalPane(w, current)
        }
        w.chat != null && hub != null -> screens.chat(current, hub, w.chat!!)
        else -> {
            BackHandler { w.closeHost() }
            // The host's modules (#71): a bottom bar whose Agents tab is the host screen.
            if (hub != null && mods != null) {
                dev.donut.modules.PhoneHostShell(current, hub, mods, moduleNav(w, current), forceAgents = w.hostEntry != null) {
                    screens.host(current, hub)
                }
            } else if (hub != null) screens.host(current, hub)
        }
    }
}

/** The ways out of a host's modules into the app's own screens. */
private fun moduleNav(w: WindowModel, current: Host) = dev.donut.modules.ModuleNav(
    openTerminal = { cmd -> w.openTerminal(current, cmd) },
    openFiles = { w.browsing = true },
    openSetup = {},
)

/**
 * Medium width and up (a tablet, an unfolded foldable, a large window): the list beside the
 * detail, as the iPad's split view. The hosts sit beside the open host; once a terminal, the
 * files or an agent's chat are up, the host's agents (or the fleet) sit beside them, so another
 * agent is one tap away.
 */
@Composable
private fun TwoPanes(w: WindowModel, current: Host?, hub: HubController?, mods: dev.donut.modules.ModulesController?, screens: Screens) {
    androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxSize()) {
        // In portrait an open host's modules get the whole width (core `shellHostsBesideHost`):
        // beside the hosts list their left column left the centre a sliver. Back shows the list.
        val wDp = maxWidth.value.toInt()
        val hDp = maxHeight.value.toInt()
        val shellOnly = current != null && hub != null && mods != null && !w.fleet &&
            w.terminal == null && !w.browsing && w.chat == null &&
            !uniffi.donut_ffi.shellHostsBesideHost(wDp.toUInt(), hDp.toUInt())
        if (shellOnly) {
            Box(Modifier.fillMaxSize().testTag("pane.detail")) {
                BackHandler { w.closeHost() }
                dev.donut.modules.WideHostShell(current!!, hub!!, mods!!, moduleNav(w, current), wDp, hDp) {
                    screens.host(current, hub)
                }
            }
        } else TwoPanesRow(w, current, hub, mods, screens)
    }
}

@Composable
private fun TwoPanesRow(w: WindowModel, current: Host?, hub: HubController?, mods: dev.donut.modules.ModulesController?, screens: Screens) {
    Row(Modifier.fillMaxSize()) {
        Box(Modifier.width(360.dp).fillMaxHeight().testTag("pane.list")) {
            when {
                w.fleet -> screens.fleet { w.fleet = false; if (w.terminal == null) w.closeHost() }
                current != null && hub != null && (w.terminal != null || w.browsing || w.chat != null) -> screens.host(current, hub)
                else -> screens.hosts(current?.id)
            }
        }
        VerticalDivider()
        Box(Modifier.weight(1f).fillMaxHeight().testTag("pane.detail")) {
            when {
                current == null -> Box(Modifier.fillMaxSize().testTag("detail.empty"), contentAlignment = Alignment.Center) {
                    Text(if (w.fleet) "Pick an agent" else "Pick a host", style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                w.browsing -> screens.files(current)
                w.terminal != null -> {
                    BackHandler { w.closeTerminal() }
                    TerminalPane(w, current)
                }
                w.chat != null && hub != null -> screens.chat(current, hub, w.chat!!)
                else -> {
                    BackHandler { w.closeHost() }
                    // main-plus's three columns (#71); the left one holds the host screen.
                    if (hub != null && mods != null) {
                        androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxSize()) {
                            dev.donut.modules.WideHostShell(current, hub, mods, moduleNav(w, current), maxWidth.value.toInt(), maxHeight.value.toInt()) {
                                screens.host(current, hub)
                            }
                        }
                    } else if (hub != null) screens.host(current, hub)
                }
            }
        }
    }
}

/** The session on screen; with none (the process was restored), it opens again. */
@Composable
private fun TerminalPane(w: WindowModel, current: Host) {
    val sid = w.sessionId?.takeIf { id -> w.sessions.sessions.any { it.id == id } }
    LaunchedEffect(sid) { if (sid == null) w.restoreOrClose(current) }
    if (sid != null) TerminalScreen(w.sessions, sid, onSelect = { w.sessionId = it }, onCloseSession = { w.closeSession() },
        onClose = { w.closeTerminal() })
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HostsScreen(store: HostStore, selected: String? = null, qrPaste: Boolean = false, onFleet: () -> Unit = {}, onOpen: (Host) -> Unit) {
    val context = LocalContext.current
    var editing by remember { mutableStateOf<Host?>(null) }
    var showKey by remember { mutableStateOf(false) }
    var scanError by remember { mutableStateOf<String?>(null) }
    var pasting by remember { mutableStateOf(false) }

    /** A code from the scanner (or the DEBUG text field): parsed strictly, shown, never applied. */
    fun scanned(text: String) {
        try {
            val e = parseEnrolment(text)
            // Shown in the editor for confirmation; nothing connects until the user saves + taps.
            editing = Host(name = e.host.substringBefore('.'), host = e.host, port = e.port.toInt(),
                user = e.user, home = e.home, pin = e.pin)
        } catch (e: EnrolException) {
            scanError = describe(e)
        }
    }

    fun scan() {
        if (qrPaste) { pasting = true; return }
        val opts = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(context, opts).startScan().addOnSuccessListener { code -> scanned(code.rawValue ?: "") }
    }

    Scaffold(
        topBar = {
            TopAppBar(title = { Text("donut") }, actions = {
                if (store.hosts.isNotEmpty()) TextButton(onClick = onFleet, Modifier.testTag("open-fleet")) { Text("Fleet") }
                IconButton(onClick = { showKey = true }) { Icon(Icons.Default.Key, "This phone's key") }
                IconButton(onClick = ::scan, Modifier.testTag("hosts.scan")) { Icon(Icons.Default.QrCodeScanner, "Scan QR") }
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
                    // Two panes: the open host stays marked in the list beside it.
                    colors = if (h.id == selected) ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.secondaryContainer)
                        else ListItemDefaults.colors(),
                    modifier = Modifier.clickable { onOpen(h) },
                )
            }
        }
    }

    editing?.let { h -> HostEditor(h, onDismiss = { editing = null }) { store.upsert(it); editing = null } }
    if (showKey) DeviceKeyDialog { showKey = false }
    scanError?.let { AlertDialog(onDismissRequest = { scanError = null }, confirmButton = {
        TextButton(onClick = { scanError = null }, Modifier.testTag("enrol.ok")) { Text("OK") } },
        text = { Text(it, Modifier.testTag("enrol.status")) }) }
    if (pasting) QrPasteDialog(onDismiss = { pasting = false }) { pasting = false; scanned(it) }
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
                    Modifier.testTag("host.pin"), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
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

/** DEBUG only (TestHooks.QR_PASTE): QR text typed in place of a scan, for UI tests. */
@Composable
private fun QrPasteDialog(onDismiss: () -> Unit, onRead: (String) -> Unit) {
    var text by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Scan enrolment QR") },
        text = {
            OutlinedTextField(text, { text = it }, Modifier.testTag("enrol.paste"), label = { Text("QR text") },
                textStyle = LocalTextStyle.current.copy(fontFamily = FontFamily.Monospace))
        },
        confirmButton = { TextButton(onClick = { onRead(text) }, Modifier.testTag("enrol.read")) { Text("Read QR text") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
