package dev.donut

import androidx.compose.ui.platform.testTag
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import uniffi.donut_ffi.AgentRow

/** A host's home: herdr agents (Needs you first) when hc is there, plus a plain shell. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun HostScreen(host: Host, hub: HubController, onPin: (String) -> Unit, onOpen: (command: String?) -> Unit, onFiles: () -> Unit, onBack: () -> Unit,
               entry: DeepLink.Dest? = null, onEntryTaken: () -> Unit = {},
               chat: String? = null, chatTap: Int = 0, onChatClosed: () -> Unit = {}) {
    var showCompany by remember { mutableStateOf(false) }
    var showForwards by remember { mutableStateOf(false) }
    var showLayouts by remember { mutableStateOf(false) }
    var showFocus by remember { mutableStateOf(FocusPins.takeOpenFocus(host.id)) }
    var showStart by remember { mutableStateOf(false) }
    var showSpend by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    var peeking by remember { mutableStateOf<AgentRow?>(null) }
    var voicing by remember { mutableStateOf<AgentRow?>(null) }
    var changesOf by remember { mutableStateOf<AgentRow?>(null) }
    // A link asked for a screen under this host: that screen alone, whatever was open before.
    // (A link's chat goes through [chat], as a push's tap does.)
    LaunchedEffect(entry) {
        val e = entry ?: return@LaunchedEffect
        showCompany = false; showForwards = false; showLayouts = false; showFocus = false
        showStart = false; showSpend = false; peeking = null; voicing = null; changesOf = null
        when (e) {
            DeepLink.Dest.Company -> showCompany = true
            DeepLink.Dest.Forwards -> showForwards = true
            DeepLink.Dest.Focus -> showFocus = true
            else -> {}
        }
        onEntryTaken()
    }
    // A push's tap (or a chat link) opens the chat over whatever this host was showing, including
    // an agent's Changes, Voice or peek sheet: left open, those hide the chat or come back over it.
    // Keyed by the tap too, so a second tap for the agent whose chat is already open still clears them.
    LaunchedEffect(chat, chatTap) {
        if (chat != null) {
            showCompany = false; showForwards = false; showLayouts = false; showFocus = false; showStart = false; showSpend = false
            changesOf = null; voicing = null; peeking = null
        }
    }
    if (showForwards) { ForwardsScreen(host) { showForwards = false }; return }
    // Once live, as iOS's CompanyRoot: a link can ask for Company while the hub is still
    // connecting, and the org read then failed with "not connected" until the agents changed.
    if (showCompany && hub.phase == HubPhase.Live) {
        CompanyScreen(hub, onAttach = { onOpen(hub.attachCommand(it)) }, onBack = { showCompany = false })
        return
    }
    changesOf?.let { a -> ChangesScreen(hub, a.address, a.name, onBack = { changesOf = null }); return }
    if (showSpend) { SpendScreen(hub, onBack = { showSpend = false }); return }
    if (showLayouts) {
        LayoutsScreen(hub, onAttach = { onOpen(hub.attachCommand(it)) }, onBack = { showLayouts = false }, hostId = host.id)
        return
    }
    if (showFocus && hub.phase == HubPhase.Live) {
        FocusScreen(hub, host.id, onAttach = { onOpen(hub.attachCommand(it)) }, onBack = { showFocus = false })
        return
    }
    if (showStart) {
        StartAgentScreen(hub, host, onStarted = { showStart = false; onOpen(hub.attachCommand(it.address)) }, onBack = { showStart = false })
        return
    }
    voicing?.let { a -> VoiceScreen(host, hub, a, onPin) { voicing = null }; return }
    // An agent's chat, opened by a push's tap (#31). Changes and Voice open over it and come back
    // to it; a host that can't connect shows the host screen with its problem instead.
    if (chat != null && (hub.phase == HubPhase.Live || hub.phase == HubPhase.Connecting)) {
        ChatScreen(hub, chat, onTerminal = { onOpen(hub.attachCommand(chat)) }, onChanges = { changesOf = it },
            onVoice = { voicing = it }, onBack = onChatClosed)
        return
    }

    Scaffold(topBar = { TopAppBar(title = { Text(host.name) }, navigationIcon = { TextButton(onClick = onBack) { Text("Back") } }) }) { pad ->
        LazyColumn(Modifier.padding(pad)) {
            when (val p = hub.phase) {
                HubPhase.Connecting -> item { ListItem(headlineContent = { Text("Connecting…") }) }
                is HubPhase.ConfirmPin -> item {
                    Column(Modifier.padding(16.dp)) {
                        Text("First connection to ${host.host}", style = MaterialTheme.typography.titleMedium)
                        Text(p.fingerprint, fontFamily = FontFamily.Monospace)
                        Button(onClick = { scope.launch { hub.trust(p.fingerprint) } }) { Text("Trust and connect") }
                    }
                }
                is HubPhase.Failed -> item { ListItem(headlineContent = { Text(p.why) }, trailingContent = {
                    TextButton(onClick = { scope.launch { hub.start() } }) { Text("Retry") } }) }
                is HubPhase.NoHc -> item { ListItem(headlineContent = { Text("No herdr on this host (${p.why}). The shell still works.") }) }
                HubPhase.Live -> {
                    hub.problem?.let { pr -> item { ListItem(headlineContent = { Text(pr, color = Color(0xFFFFA500)) }) } }
                    item { ListItem(headlineContent = { Text("Company") }, modifier = Modifier.combinedClickable(onClick = { showCompany = true })) }
                    item { ListItem(headlineContent = { Text("Spend") }, modifier = Modifier.combinedClickable(onClick = { showSpend = true })) }
                    item { ListItem(headlineContent = { Text("Layouts") }, modifier = Modifier.combinedClickable(onClick = { showLayouts = true })) }
                    FocusPins.pin?.takeIf { it.hostId == host.id }?.let { p -> item {
                        ListItem(headlineContent = { Text("Focus · ${p.name}") }, modifier = Modifier.combinedClickable(onClick = { showFocus = true }))
                    } }
                    item { ListItem(headlineContent = { Text("Start agent") }, modifier = Modifier.testTag("host.startAgent").combinedClickable(onClick = { showStart = true })) }
                    val (blocked, others) = hub.agents.partition { it.blocked }
                    if (blocked.isNotEmpty()) {
                        item { Text("Needs you", Modifier.padding(16.dp, 12.dp, 16.dp, 4.dp), style = MaterialTheme.typography.labelLarge) }
                        items(blocked, key = { it.address }) { a ->
                            Column {
                                AgentItem(a, onOpen = { onOpen(hub.attachCommand(a.address)) }, onPeek = { peeking = a },
                                    pinned = FocusPins.isPinned(host.id, a.address), onPin = { FocusPins.toggle(host.id, a.address, a.name) })
                                PromptAnswers(hub, a, onOpenTerminal = { onOpen(hub.attachCommand(a.address)) }, compact = true)
                            }
                        }
                    }
                    item { Text("Agents", Modifier.padding(16.dp, 12.dp, 16.dp, 4.dp), style = MaterialTheme.typography.labelLarge) }
                    items(others, key = { it.address }) { a ->
                        AgentItem(a, onOpen = { onOpen(hub.attachCommand(a.address)) }, onPeek = { peeking = a },
                            pinned = FocusPins.isPinned(host.id, a.address), onPin = { FocusPins.toggle(host.id, a.address, a.name) })
                    }
                }
            }
            item { HorizontalDivider() }
            item { ListItem(headlineContent = { Text("Shell") }, modifier = Modifier.combinedClickable(onClick = { onOpen(null) })) }
            item { ListItem(headlineContent = { Text("Files") }, modifier = Modifier.combinedClickable(onClick = onFiles)) }
            item { ListItem(headlineContent = { Text("Port forwards") }, modifier = Modifier.combinedClickable(onClick = { showForwards = true })) }
            if (hub.phase == HubPhase.Live) item {
                ListItem(headlineContent = { Text("hc picker") }, modifier = Modifier.combinedClickable(onClick = { onOpen(hub.attachCommand(null)) }))
            }
        }
    }

    peeking?.let { a ->
        ModalBottomSheet(onDismissRequest = { peeking = null }) {
            // The sheet's state lives in the sheet's own composition. Kept in HostScreen, a result
            // that came back while the sheet was still coming up never reached it: Peek sat on "…"
            // for good (one Peek in four to eight right after hc's restart; on screen too).
            var chat by remember(a.address) { mutableStateOf(a.hasTranscript) }
            var bubbles by remember(a.address) { mutableStateOf<List<uniffi.donut_ffi.Bubble>>(emptyList()) }
            var peekText by remember(a.address) { mutableStateOf("…") }
            LaunchedEffect(a.address, chat) {
                if (chat) while (true) { bubbles = runCatching { hub.transcript(a.address) }.getOrDefault(bubbles); kotlinx.coroutines.delay(3000) }
                else { peekText = "…"; peekText = hub.peek(a.address) }
            }
            Row(Modifier.padding(horizontal = 16.dp).testTag("peek.sheet"), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
                Text(a.name, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                if (a.hasTranscript) {
                    FilterChip(selected = chat, onClick = { chat = true }, label = { Text("Chat") })
                    Spacer(Modifier.width(6.dp))
                    FilterChip(selected = !chat, onClick = { chat = false }, label = { Text("Screen") })
                    Spacer(Modifier.width(6.dp))
                    AssistChip(onClick = { peeking = null; changesOf = a }, label = { Text("Changes") })
                    Spacer(Modifier.width(6.dp))
                    AssistChip(onClick = { peeking = null; voicing = a }, label = { Text("Voice") })
                }
            }
            // Removed or finished while peeking: say so instead of showing it as if it were live
            // (the chat stopped updating and the screen stayed as it was, with no sign why).
            if (hub.phase == HubPhase.Live && hub.agents.none { it.address == a.address || it.name == a.name }) {
                Text("${a.name} is gone: hc no longer lists it (removed or finished).",
                    Modifier.padding(horizontal = 16.dp, vertical = 8.dp), color = Color(0xFFFFA500))
            }
            // One-tap answers while it is blocked (#8), from the live row.
            hub.agents.firstOrNull { it.address == a.address }?.takeIf { it.blocked }?.let { live ->
                PromptAnswers(hub, live, onOpenTerminal = { peeking = null; onOpen(hub.attachCommand(live.address)) })
            }
            if (chat) Column(Modifier.padding(12.dp).verticalScroll(rememberScrollState())) {
                bubbles.forEach { b -> ChatBubble(b) }
            } else Text(peekText, Modifier.padding(16.dp).verticalScroll(rememberScrollState()), fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.bodySmall)
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun AgentItem(a: AgentRow, onOpen: () -> Unit, onPeek: () -> Unit, pinned: Boolean = false, onPin: () -> Unit = {}) {
    val color = when (a.state) { "blocked" -> Color(0xFFFFA500); "working" -> Color(0xFF4CAF50); "error" -> Color.Red; else -> Color.Gray }
    val sub = buildString {
        append(if (a.blocked) "blocked · ${a.blockedKind ?: "needs input"}" else a.state)
        a.message?.takeIf { it.isNotEmpty() }?.let { append(" · $it") }
    }
    ListItem(
        leadingContent = { Box(Modifier.size(10.dp).background(color, CircleShape)) },
        headlineContent = { Text(a.name, maxLines = 1) },
        supportingContent = { Text(sub, maxLines = 1) },
        trailingContent = { TextButton(onClick = onPin) { Text(if (pinned) "Unpin" else "Pin") } },
        modifier = Modifier.combinedClickable(onClick = onOpen, onLongClick = onPeek),
    )
}

@Composable
internal fun ChatBubble(b: uniffi.donut_ffi.Bubble) {
    when (b.kind) {
        uniffi.donut_ffi.BubbleKind.TOOL -> Text("🔧 " + b.text, Modifier.padding(4.dp), fontFamily = FontFamily.Monospace,
            style = MaterialTheme.typography.bodySmall, color = Color.Gray)
        uniffi.donut_ffi.BubbleKind.USER -> Row(Modifier.fillMaxWidth().padding(vertical = 3.dp)) {
            Spacer(Modifier.weight(1f).widthIn(min = 40.dp))
            Text(b.text, Modifier.background(Accent, androidx.compose.foundation.shape.RoundedCornerShape(16.dp)).padding(10.dp), color = Color.Black)
        }
        uniffi.donut_ffi.BubbleKind.ASSISTANT -> Row(Modifier.fillMaxWidth().padding(vertical = 3.dp)) {
            Text(b.text, Modifier.background(MaterialTheme.colorScheme.surfaceVariant, androidx.compose.foundation.shape.RoundedCornerShape(16.dp)).padding(10.dp))
            Spacer(Modifier.weight(1f).widthIn(min = 40.dp))
        }
    }
}
