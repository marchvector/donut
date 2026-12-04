package dev.donut

import android.content.Context
import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import uniffi.donut_ffi.Bubble
import uniffi.donut_ffi.BubbleKind
import uniffi.donut_ffi.isValidAddress

/**
 * An agent's Claude conversation as bubbles, refreshed while open (#32; mirrors iOS ChatView.swift).
 * Replying happens in the terminal; the only keys sent from here are explicit taps on a blocked
 * prompt's answer buttons (PromptAnswers), so nothing can type into an agent by accident.
 *
 * Opened by [address] alone (an agent row, Needs you, a notification tap): until hc lists it the
 * screen says it is connecting, and once hc no longer lists it (removed or finished) it says so
 * instead of showing a stale conversation as if it were live.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChatScreen(host: Host, hub: HubController, address: String, onOpen: (command: String) -> Unit,
               onPin: (String) -> Unit, onBack: () -> Unit) {
    // The live row, or the last one seen (its name stays in the title once it is gone).
    val live = hub.agents.firstOrNull { it.address == address }
    var seen by remember(address) { mutableStateOf(live) }
    if (live != null && live != seen) seen = live
    var bubbles by remember(address) { mutableStateOf<List<Bubble>>(emptyList()) }
    var error by remember(address) { mutableStateOf<String?>(null) }
    var loaded by remember(address) { mutableStateOf(false) }
    var changes by remember(address) { mutableStateOf(false) }
    var voice by remember(address) { mutableStateOf(false) }

    val agent = seen
    if (changes && agent != null) { ChangesScreen(hub, address, agent.name, onBack = { changes = false }); return }
    if (voice && agent != null) { VoiceScreen(host, hub, agent, onPin) { voice = false }; return }
    BackHandler(onBack = onBack)

    val isLive = hub.phase == HubPhase.Live
    // Only read once hc has listed it: a notification tap arrives before the hub is up. Read again
    // at once when hc stops listing it, so the chat says why at once (not at the next refresh).
    LaunchedEffect(address, isLive && agent != null, live == null) {
        if (!isLive || agent == null) return@LaunchedEffect
        while (true) {
            runCatching { hub.transcript(address) }
                .onSuccess { bubbles = it; error = null }
                .onError { error = describe(it) }
            loaded = true
            delay(3_000)
        }
    }
    val list = rememberLazyListState()
    LaunchedEffect(bubbles.size) { if (bubbles.isNotEmpty()) list.animateScrollToItem(bubbles.size - 1) }

    Scaffold(
        Modifier.testTag("chat.screen"),
        topBar = {
            TopAppBar(
                title = { Text(agent?.name ?: address, maxLines = 1) },
                navigationIcon = { TextButton(onClick = onBack, Modifier.testTag("chat.back")) { Text("Back") } },
                actions = {
                    if (agent != null) {
                        TextButton(onClick = { changes = true }, Modifier.testTag("chat.changes")) { Text("Changes") }
                        TextButton(onClick = { voice = true }, Modifier.testTag("chat.voice")) { Text("Voice") }
                    }
                    if (isLive) TextButton(onClick = { onOpen(hub.attachCommand(address)) }, Modifier.testTag("chat.terminal")) {
                        Text("Terminal")
                    }
                },
            )
        },
        bottomBar = {
            // One-tap answers while the agent is blocked (#8): the live row, not the one we opened with.
            live?.takeIf { it.blocked }?.let { a ->
                Surface(tonalElevation = 3.dp) {
                    Box(Modifier.navigationBarsPadding().padding(12.dp)) {
                        PromptAnswers(hub, a, onOpenTerminal = { onOpen(hub.attachCommand(a.address)) })
                    }
                }
            }
        },
    ) { pad ->
        Column(Modifier.padding(pad).fillMaxSize()) {
            when (val p = hub.phase) {
                HubPhase.Connecting -> Notice("Connecting…")
                is HubPhase.ConfirmPin -> Notice("The host's key needs confirming: open the host first.")
                is HubPhase.Failed -> Notice(p.why)
                is HubPhase.NoHc -> Notice("No herdr on this host (${p.why}).")
                HubPhase.Live -> {
                    hub.problem?.let { Notice(it, Orange) }
                    if (agent == null) Notice("$address isn't running on this host.", Orange)
                    else if (live == null) Notice("${agent.name} is gone: hc no longer lists it (removed or finished).", Orange)
                }
            }
            error?.let { Notice(it, Color.Gray, Modifier.testTag("chat.error")) }
            if (agent != null && loaded && error == null && bubbles.isEmpty()) Notice("No messages yet.", Color.Gray)
            LazyColumn(Modifier.weight(1f).fillMaxWidth().testTag("chat.list"), state = list,
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)) {
                itemsIndexed(bubbles) { _, b -> ChatBubbleView(b) }
            }
        }
    }
}

private val Orange = Color(0xFFFFA500)

@Composable
private fun Notice(text: String, color: Color = Color.Unspecified, modifier: Modifier = Modifier) =
    Text(text, modifier.padding(horizontal = 16.dp, vertical = 8.dp), color = color, style = MaterialTheme.typography.bodySmall)

/** One transcript entry. Selectable, never tappable: transcript text is untrusted. */
@Composable
fun ChatBubbleView(b: Bubble) {
    when (b.kind) {
        BubbleKind.TOOL -> Text("🔧 " + b.text, Modifier.fillMaxWidth().padding(horizontal = 6.dp), fontFamily = FontFamily.Monospace,
            style = MaterialTheme.typography.bodySmall, color = Color.Gray, maxLines = 2)
        BubbleKind.USER -> Row(Modifier.fillMaxWidth()) {
            Spacer(Modifier.weight(1f).widthIn(min = 40.dp))
            SelectionContainer {
                Text(b.text, Modifier.background(Accent.copy(alpha = 0.85f), RoundedCornerShape(16.dp)).padding(10.dp), color = Color.Black)
            }
        }
        BubbleKind.ASSISTANT -> Row(Modifier.fillMaxWidth()) {
            val text = remember(b.text) { inertMarkdown(b.text) }
            SelectionContainer(Modifier.weight(1f, fill = false)) {
                Text(text, Modifier.background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(16.dp)).padding(10.dp))
            }
            Spacer(Modifier.widthIn(min = 40.dp))
        }
    }
}

/**
 * Inline Markdown for readability (bold, italic, code, strikethrough), but transcript text is
 * untrusted, so a link keeps only its label, as plain text: the result never carries a URL or
 * LinkAnnotation, and nothing in it can be tapped (iOS BubbleView.inert). Raw HTML stays literal
 * text. One pass: a delimiter with no partner later in the text is literal, never styled.
 */
fun inertMarkdown(s: String): AnnotatedString {
    // Where each delimiter last occurs, so an opener with no closer after it is plain text.
    val lastBold = s.lastIndexOf("**")
    val lastStrike = s.lastIndexOf("~~")
    // A lone star (not half of a "**"), which is what closes italics.
    val lastStar = (s.length - 1 downTo 0).firstOrNull { j ->
        s[j] == '*' && s.getOrNull(j - 1) != '*' && s.getOrNull(j + 1) != '*'
    } ?: -1
    val lastTick = s.lastIndexOf('`')
    var bold = false; var italic = false; var strike = false
    fun style() = SpanStyle(
        fontWeight = if (bold) FontWeight.Bold else null,
        fontStyle = if (italic) FontStyle.Italic else null,
        textDecoration = if (strike) TextDecoration.LineThrough else null,
    )
    return buildAnnotatedString {
        val plain = StringBuilder()
        fun flush() {
            if (plain.isEmpty()) return
            val st = style()
            if (st == SpanStyle()) append(plain.toString()) else { pushStyle(st); append(plain.toString()); pop() }
            plain.setLength(0)
        }
        var i = 0
        while (i < s.length) {
            val c = s[i]
            when {
                c == '\\' && i + 1 < s.length && s[i + 1] in "\\`*_~[]()#!<>" -> { plain.append(s[i + 1]); i += 2 }
                c == '`' -> {
                    val end = if (i < lastTick) s.indexOf('`', i + 1) else -1
                    if (end < 0) { plain.append(c); i++ } else {
                        flush()
                        pushStyle(style().merge(SpanStyle(fontFamily = FontFamily.Monospace)))
                        append(s, i + 1, end); pop()
                        i = end + 1
                    }
                }
                s.startsWith("**", i) -> { if (bold || i < lastBold - 1) { flush(); bold = !bold } else plain.append("**"); i += 2 }
                s.startsWith("~~", i) -> { if (strike || i < lastStrike - 1) { flush(); strike = !strike } else plain.append("~~"); i += 2 }
                c == '*' && (italic || i < lastStar) -> { flush(); italic = !italic; i++ }
                c == '[' -> {
                    // [label](destination): the label, as plain text; the destination is dropped.
                    val close = s.indexOf(']', i + 1)
                    val paren = if (close >= 0 && close + 1 < s.length && s[close + 1] == '(') s.indexOf(')', close + 2) else -1
                    if (paren < 0 || s.indexOf('\n', i).let { it in (i + 1) until paren }) { plain.append(c); i++ }
                    else {
                        // Link labels may carry emphasis markers; they are shown as written.
                        plain.append(s, i + 1, close)
                        i = paren + 1
                    }
                }
                else -> { plain.append(c); i++ }
            }
        }
        flush()
    }
}

/**
 * Where a request to open an agent's chat goes (a notification tap, #31): MainActivity takes it
 * as an Intent with [ACTION] and these extras. MainActivity is exported, so they are untrusted:
 * only a saved host whose key is already pinned, and a well-formed agent address, open anything
 * (mirrors iOS pushTarget). A route that can't be opened goes nowhere.
 */
object ChatRoute {
    const val ACTION = "dev.donut.OPEN_CHAT"
    const val HOST = "donut.route"
    const val ADDRESS = "donut.address"

    data class Target(val hostId: String, val address: String)

    fun intent(context: Context, hostId: String, address: String): Intent =
        Intent(context, MainActivity::class.java).setAction(ACTION).putExtra(HOST, hostId).putExtra(ADDRESS, address)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)

    fun target(hostId: String?, address: String?, hosts: List<Host>): Target? {
        if (hostId == null || address == null || hostId.length > 64 || address.length > 256) return null
        if (!isValidAddress(address)) return null
        if (hosts.none { it.id == hostId && it.pin != null }) return null
        return Target(hostId, address)
    }

    /**
     * The chat [intent] asks for: [ACTION], or a push's own tap ([Push.ACTION_TAP], the same
     * extras). An intent Recents replays (FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) is no one's tap,
     * so it opens nothing, as a replayed link doesn't.
     */
    fun from(intent: Intent?, hosts: List<Host>): Target? {
        if (intent?.action != ACTION && intent?.action != Push.ACTION_TAP) return null
        if ((intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return null
        return target(runCatching { intent.getStringExtra(HOST) }.getOrNull(),
            runCatching { intent.getStringExtra(ADDRESS) }.getOrNull(), hosts)
    }
}
