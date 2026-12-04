package dev.donut

import androidx.compose.ui.platform.testTag
import android.content.ClipboardManager
import android.net.ConnectivityManager
import android.net.Network
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.launch
import uniffi.donut_ffi.TermKey

/**
 * The session [currentId] (WindowModel.sessionId: the keyboard shortcuts and the palette switch it
 * too) with a chip per open session. [onCloseSession] ends the one on screen; [onClose] leaves the
 * terminal with the sessions still running.
 */
@Composable
fun TerminalScreen(sessions: SessionStore, currentId: String, onSelect: (String) -> Unit, onCloseSession: () -> Unit, onClose: () -> Unit) {
    val session = sessions.sessions.firstOrNull { it.id == currentId } ?: run { SideEffect { onClose() }; return }
    val host = session.host
    val controller = session.controller
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    DisposableEffect(Unit) {
        val cm = context.getSystemService(ConnectivityManager::class.java)
        val cb = object : ConnectivityManager.NetworkCallback() {
            private var first = true
            override fun onAvailable(network: Network) { if (first) first = false else sessions.networkChanged() }
            override fun onLost(network: Network) = sessions.networkChanged()
        }
        cm.registerDefaultNetworkCallback(cb)
        onDispose { cm.unregisterNetworkCallback(cb) }
    }
    // Leaving the terminal (to the host, Files, a chat) takes its keyboard with it: left up, it
    // covered the next screen and took that screen's first Back to close itself.
    val root = androidx.compose.ui.platform.LocalView.current
    DisposableEffect(Unit) {
        onDispose {
            (root.context as? android.app.Activity)?.window?.let {
                androidx.core.view.WindowCompat.getInsetsController(it, root).hide(androidx.core.view.WindowInsetsCompat.Type.ime())
            }
        }
    }

    // A phone in landscape with the keyboard up has ~280 px above the keyboard: the session chips
    // and the key bar took all of it and the terminal was 0 px high (one row, which showed only the
    // prompt: what you typed scrolled away at once). There, the chips give way to the terminal.
    // Short windows only: a tablet or an unfolded foldable in landscape has room for both (there
    // the chips, and the session switching they offer, had gone whenever the keyboard was up).
    @OptIn(ExperimentalLayoutApi::class)
    val compact = WindowInsets.isImeVisible && androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp < 480
    Column(Modifier.fillMaxSize().background(Color(TerminalGridView.BACKGROUND)).systemBarsPadding().imePadding()) {
        if (!compact) Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            sessions.sessions.forEach { s ->
                // The remote sets titles: keep them short and say which host they're on.
                FilterChip(selected = s.id == currentId, onClick = { onSelect(s.id) }, modifier = Modifier.testTag("session-chip"),
                    label = { Text("${s.host.name} · ${s.label.take(40)}", maxLines = 1) })
            }
            TextButton(onClick = onCloseSession) { Text("Close") }
        }
        when (val p = controller.phase) {
            Phase.Connecting -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                CircularProgressIndicator()
            }
            is Phase.ConfirmPin -> Column(Modifier.padding(16.dp)) {
                Text("First connection to ${host.host}", style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(8.dp))
                Text(p.fingerprint, fontFamily = FontFamily.Monospace)
                Spacer(Modifier.height(8.dp))
                Text("Compare with `ssh-keygen -l -E sha256 -f /etc/ssh/ssh_host_ed25519_key.pub` on the host.",
                    style = MaterialTheme.typography.bodySmall)
                Spacer(Modifier.height(16.dp))
                Button(onClick = { scope.launch { controller.trust(p.fingerprint) } }) { Text("Trust and connect") }
            }
            is Phase.PinMismatch -> Message("Host key changed",
                "Expected ${p.expected}\nGot ${p.got}\n\nThis can mean the host was reinstalled, or someone is in the middle. Not connecting.")
            is Phase.Failed -> Message("Couldn't connect", p.why) {
                Button(onClick = { scope.launch { controller.connect() } }) { Text("Retry") }
            }
            Phase.Live, is Phase.Ended -> {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    key(currentId) { AndroidView(
                        factory = { ctx -> TerminalGridView(ctx, controller).also { it.post { it.showKeyboard() } } },
                        update = { v -> controller.frame; v.refresh() },
                        modifier = Modifier.fillMaxSize(),
                    ) }
                    controller.staleSeconds?.let {
                        Text("No contact for ${it}s; mosh will catch up", Modifier.align(Alignment.TopCenter).padding(8.dp)
                            .background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(50)).padding(horizontal = 12.dp, vertical = 6.dp),
                            style = MaterialTheme.typography.bodySmall)
                    }
                    controller.notice?.let { n ->
                        LaunchedEffect(n) { kotlinx.coroutines.delay(5000); controller.notice = null }
                        Text(n, Modifier.align(Alignment.TopCenter).padding(8.dp)
                            .background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(8.dp)).padding(8.dp),
                            style = MaterialTheme.typography.bodySmall)
                    }
                    if (p is Phase.Ended) {
                        Row(Modifier.align(Alignment.BottomCenter).padding(12.dp)
                            .background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(10.dp)).padding(10.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            Text(p.why, Modifier.weight(1f))
                            TextButton(onClick = { scope.launch { controller.disconnect(); controller.connect() } }) { Text("Reconnect") }
                            TextButton(onClick = onClose) { Text("Close") }
                        }
                    }
                }
                KeyBar(controller)
                if (controller.composing) ComposeSheet(controller) { controller.composing = false }
            }
        }
    }
}

@Composable
private fun Message(title: String, body: String, action: @Composable () -> Unit = {}) {
    Column(Modifier.fillMaxSize().padding(24.dp), verticalArrangement = Arrangement.Center) {
        Text(title, style = MaterialTheme.typography.titleLarge)
        Spacer(Modifier.height(8.dp))
        Text(body, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
        Spacer(Modifier.height(16.dp))
        action()
    }
}

/** Esc, sticky Ctrl/Alt, Tab, arrows and the symbols soft keyboards bury. */
@Composable
fun KeyBar(c: TerminalController) {
    val context = LocalContext.current
    val symbols = listOf("|", "~", "/", "-", "_", "`", "{", "}", "[", "]", "<", ">", "$", "&")
    Row(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surface).horizontalScroll(rememberScrollState())
        .padding(horizontal = 8.dp, vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Key("mic", "keybar.compose") { c.composing = true }
        Key("esc") { c.key(TermKey.Escape) }
        Sticky("ctrl", c.ctrl) { c.ctrl = c.ctrl.next() }
        Sticky("alt", c.alt) { c.alt = c.alt.next() }
        Key("tab") { c.key(TermKey.Tab) }
        Key("↑") { c.key(TermKey.Up) }
        Key("↓") { c.key(TermKey.Down) }
        Key("←") { c.key(TermKey.Left) }
        Key("→") { c.key(TermKey.Right) }
        Key("^C") { c.ctrlC() }
        symbols.forEach { s -> Key(s) { c.type(s) } }
        // The whole screen, as on iOS (TerminalView.copy); marked sensitive (#35).
        Key("copy") {
            c.terminal?.text()?.joinToString("\n")?.let { SensitiveClip.copy(context, "terminal", it) }
        }
        Key("paste") {
            context.getSystemService(ClipboardManager::class.java).primaryClip?.getItemAt(0)?.coerceToText(context)
                ?.let { c.paste(it.toString()) }
        }
    }
}

/**
 * What TalkBack says for a key (iOS KeyBar.spoken): a glyph alone ("↑", "^C", "`") is read as
 * punctuation or not at all.
 */
val SPOKEN_KEYS = mapOf(
    "mic" to "Compose or dictate",
    "esc" to "Escape", "tab" to "Tab", "↑" to "Up arrow", "↓" to "Down arrow", "←" to "Left arrow",
    "→" to "Right arrow", "^C" to "Control C", "|" to "Vertical bar", "~" to "Tilde", "/" to "Slash",
    "-" to "Hyphen", "_" to "Underscore", "`" to "Backtick", "{" to "Left brace", "}" to "Right brace",
    "[" to "Left bracket", "]" to "Right bracket", "<" to "Less than", ">" to "Greater than",
    "$" to "Dollar", "&" to "Ampersand", "paste" to "Paste",
)

@Composable
private fun Key(label: String, tag: String = "key.$label", onClick: () -> Unit) {
    FilledTonalButton(onClick = onClick, contentPadding = PaddingValues(horizontal = 10.dp), shape = RoundedCornerShape(6.dp),
        modifier = Modifier.heightIn(min = 36.dp).testTag(tag).semantics { contentDescription = SPOKEN_KEYS[label] ?: label }) {
        // The glyph is drawn, not read: the button's description says the key's name.
        Text(label, Modifier.clearAndSetSemantics {}, fontFamily = FontFamily.Monospace)
    }
}

@Composable
private fun Sticky(label: String, state: dev.donut.Sticky, onClick: () -> Unit) {
    val colors = when (state) {
        dev.donut.Sticky.OFF -> ButtonDefaults.filledTonalButtonColors()
        dev.donut.Sticky.ONCE -> ButtonDefaults.filledTonalButtonColors(containerColor = Accent.copy(alpha = 0.6f), contentColor = Color.Black)
        dev.donut.Sticky.LOCKED -> ButtonDefaults.filledTonalButtonColors(containerColor = Accent, contentColor = Color.Black)
    }
    // The armed / locked state is otherwise only a colour (iOS: accessibilityValue + isSelected).
    FilledTonalButton(onClick = onClick, colors = colors, contentPadding = PaddingValues(horizontal = 10.dp),
        shape = RoundedCornerShape(6.dp), modifier = Modifier.heightIn(min = 36.dp).testTag("key.$label").semantics {
            contentDescription = if (label == "ctrl") "Control" else "Alt"
            stateDescription = when (state) { dev.donut.Sticky.OFF -> "Off"; dev.donut.Sticky.ONCE -> "Next key"; dev.donut.Sticky.LOCKED -> "Locked" }
            selected = state != dev.donut.Sticky.OFF
        }) { Text(label, Modifier.clearAndSetSemantics {}, fontFamily = FontFamily.Monospace) }
}
