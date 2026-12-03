package dev.donut

import android.app.Activity
import android.content.Intent
import android.speech.RecognizerIntent
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.donut_ffi.AgentRow
import uniffi.donut_ffi.Bubble
import uniffi.donut_ffi.BubbleKind
import uniffi.donut_ffi.DonutException
import uniffi.donut_ffi.FocusChoice
import uniffi.donut_ffi.LayoutView

/** Focus mode: the pinned agent full screen. The pin is saved, so this comes back after relaunch. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FocusScreen(hub: HubController, hostId: String, onAttach: (String) -> Unit, onBack: () -> Unit) {
    BackHandler(onBack = onBack)
    val p = FocusPins.pin
    Scaffold(topBar = { TopAppBar(title = { Text("Focus") }, navigationIcon = { TextButton(onClick = onBack) { Text("Back") } }) }) { pad ->
        Box(Modifier.padding(pad).fillMaxSize()) {
            if (p != null && p.hostId == hostId) {
                key(p.address) { FocusPanel(hub, hostId, p.address, p.name, onAttach) }
            } else {
                Text("Nothing pinned. Pin an agent from its row to keep it here.", Modifier.padding(24.dp))
            }
        }
    }
}

/** The `focus` layout style: the layout's agents one at a time, swiped like pages, pinned first. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun FocusLayoutPager(hub: HubController, hostId: String, view: LayoutView, onAttach: (String) -> Unit, modifier: Modifier = Modifier) {
    val pinned = FocusPins.pin?.takeIf { it.hostId == hostId }?.address
    val items = view.groups.flatMap { it.items }.sortedBy { if (it.address == pinned) 0 else 1 }
    if (items.isEmpty()) {
        Text(view.problem ?: "Nothing matches this layout right now.", modifier.padding(24.dp))
        return
    }
    val pager = rememberPagerState { items.size }
    Column(modifier) {
        if (items.size > 1) Text("${pager.currentPage + 1} of ${items.size}", Modifier.padding(horizontal = 16.dp),
            style = MaterialTheme.typography.labelSmall)
        HorizontalPager(pager, Modifier.weight(1f), key = { items[it].address }) { i ->
            FocusPanel(hub, hostId, items[i].address, items[i].name, onAttach)
        }
    }
}

/**
 * One agent, full height: status, its conversation (or screen when hc doesn't know its Claude
 * session), one-tap answers while it's blocked, and a quick-reply bar typed into its terminal
 * through hc. Mirrors iOS `FocusPanel`.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun FocusPanel(hub: HubController, hostId: String, address: String, name: String, onAttach: (String) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snippets = remember { SnippetStore(context) }
    // Follows hub events; the pin may have moved to a new address.
    val a: AgentRow? = remember(hub.agents, address, name) { hub.pinned(address, name) }
    var bubbles by remember(address) { mutableStateOf<List<Bubble>>(emptyList()) }
    var screen by remember(address) { mutableStateOf("") }
    var choices by remember(address) { mutableStateOf<List<FocusChoice>>(emptyList()) }
    var draft by remember(address) { mutableStateOf("") }
    var note by remember(address) { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var forceText by remember { mutableStateOf<String?>(null) }
    var keysMenu by remember { mutableStateOf(false) }
    val list = rememberLazyListState()

    val speech = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        if (r.resultCode == Activity.RESULT_OK) {
            r.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.let { said ->
                draft += (if (draft.isEmpty() || draft.endsWith(' ') || draft.endsWith('\n')) "" else " ") + said
            }
        }
    }

    LaunchedEffect(a?.address, a?.name) {
        a?.let { FocusPins.follow(hostId, address, it.address, it.name) }
    }
    LaunchedEffect(a?.address) {
        val row = a ?: return@LaunchedEffect
        while (true) {
            if (row.hasTranscript) runCatching { hub.transcript(row.address) }.onSuccess { bubbles = it }
            else hub.readScreen(row.address, 60u)?.let { t -> screen = t.lines().dropLastWhile { it.isBlank() }.joinToString("\n") }
            delay(3000)
        }
    }
    LaunchedEffect(a?.address, a?.state, a?.turn, a?.statusMs) {
        val row = a
        choices = if (row != null && row.blocked) runCatching { hub.choices(row.address) }.getOrDefault(emptyList()) else emptyList()
    }
    LaunchedEffect(bubbles.size, screen) {
        val n = list.layoutInfo.totalItemsCount
        if (n > 0) list.scrollToItem(n - 1)
    }

    fun send(text: String, force: Boolean) {
        val row = a ?: return
        scope.launch {
            busy = true
            try {
                hub.sendReply(row.address, text, force)
                if (text == draft) draft = ""
                note = null
            } catch (e: DonutException.Network) {
                note = e.message
                if (!force && row.blocked) forceText = text
            } catch (e: Exception) {
                note = e.message ?: e.toString()
            } finally { busy = false }
        }
    }

    Column(Modifier.fillMaxSize().imePadding()) {
        // Header: status and pin.
        Row(Modifier.padding(12.dp, 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(10.dp).background(focusColor(a?.state ?: "lost"), CircleShape))
            Spacer(Modifier.width(10.dp))
            Column(Modifier.weight(1f)) {
                Text(a?.name ?: name, style = MaterialTheme.typography.titleMedium, maxLines = 1)
                Text(a?.let { focusSubtitle(it) } ?: "Not running on this host now", style = MaterialTheme.typography.bodySmall, maxLines = 2)
            }
            if (a != null) TextButton(onClick = { onAttach(a.address) }) { Text("Terminal") }
            val here = a?.address ?: address
            val on = FocusPins.isPinned(hostId, here)
            IconButton(onClick = { FocusPins.toggle(hostId, here, a?.name ?: name) }) {
                Icon(if (on) Icons.Filled.PushPin else Icons.Outlined.PushPin, if (on) "Unpin" else "Pin")
            }
        }
        HorizontalDivider()
        LazyColumn(Modifier.weight(1f).padding(horizontal = 12.dp), state = list) {
            if (a?.hasTranscript == true) items(bubbles.size) { i -> FocusBubble(bubbles[i]) }
            else item { Text(screen, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall) }
        }
        if (a != null && a.blocked && choices.isNotEmpty()) {
            Column(Modifier.fillMaxWidth().background(Color(0x1FFFA500)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(a.message?.takeIf { it.isNotEmpty() } ?: "It needs an answer", style = MaterialTheme.typography.titleSmall, maxLines = 3)
                choices.forEach { c ->
                    OutlinedButton(enabled = !busy, modifier = Modifier.fillMaxWidth(), onClick = {
                        scope.launch {
                            busy = true
                            try { hub.answer(a.address, c.key, c.label); note = null; choices = emptyList() }
                            catch (e: Exception) { note = e.message; choices = runCatching { hub.choices(a.address) }.getOrDefault(emptyList()) }
                            finally { busy = false }
                        }
                    }) {
                        Text(c.key + "  ", fontFamily = FontFamily.Monospace)
                        Text(c.label, Modifier.weight(1f))
                        if (c.selected) Text("◂")
                    }
                }
            }
        }
        note?.let { Text(it, Modifier.padding(12.dp, 6.dp), color = Color(0xFFFFA500), style = MaterialTheme.typography.bodySmall) }
        if (a != null && a.state != "finished" && a.state != "lost") {
            Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Box {
                    AssistChip(onClick = { keysMenu = true }, label = { Text("Keys") })
                    DropdownMenu(expanded = keysMenu, onDismissRequest = { keysMenu = false }) {
                        listOf("Esc (stop)" to "esc", "Enter" to "enter", "Ctrl+C" to "ctrl+c").forEach { (label, key) ->
                            DropdownMenuItem(text = { Text(label) }, onClick = {
                                keysMenu = false
                                scope.launch { note = runCatching { hub.pressKey(a.address, key) }.exceptionOrNull()?.message }
                            })
                        }
                    }
                }
                snippets.items.forEach { s -> AssistChip(onClick = { draft += s }, label = { Text(s, maxLines = 1) }) }
            }
            Row(Modifier.padding(horizontal = 12.dp).padding(bottom = 8.dp), verticalAlignment = Alignment.Bottom) {
                FilledTonalIconButton(onClick = {
                    speech.launch(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                        .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
                        .putExtra(RecognizerIntent.EXTRA_PROMPT, "Reply to ${a.name}"))
                }) { Icon(Icons.Default.Mic, "Dictate") }
                OutlinedTextField(draft, { draft = it }, Modifier.weight(1f).padding(horizontal = 6.dp), maxLines = 5,
                    placeholder = { Text("Reply to ${a.name}…") })
                Button(enabled = !busy && draft.isNotBlank(), onClick = { send(draft, false) }) { Text(if (busy) "…" else "Send") }
            }
        }
    }

    forceText?.let { t ->
        AlertDialog(
            onDismissRequest = { forceText = null },
            title = { Text("Send anyway?") },
            text = { Text("It's waiting on a question. What you type may answer it.") },
            confirmButton = { TextButton(onClick = { forceText = null; send(t, true) }) { Text("Send anyway") } },
            dismissButton = { TextButton(onClick = { forceText = null }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun FocusBubble(b: Bubble) {
    when (b.kind) {
        BubbleKind.TOOL -> Text("🔧 " + b.text, Modifier.padding(4.dp), fontFamily = FontFamily.Monospace,
            style = MaterialTheme.typography.bodySmall, color = Color.Gray, maxLines = 2)
        BubbleKind.USER -> Row(Modifier.fillMaxWidth().padding(vertical = 3.dp)) {
            Spacer(Modifier.weight(1f).widthIn(min = 40.dp))
            Text(b.text, Modifier.background(Accent, RoundedCornerShape(16.dp)).padding(10.dp), color = Color.Black)
        }
        BubbleKind.ASSISTANT -> Row(Modifier.fillMaxWidth().padding(vertical = 3.dp)) {
            Text(b.text, Modifier.background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(16.dp)).padding(10.dp))
            Spacer(Modifier.weight(1f).widthIn(min = 40.dp))
        }
    }
}

private fun focusSubtitle(a: AgentRow) = buildString {
    append(if (a.blocked) "blocked · ${a.blockedKind ?: "needs input"}" else a.state)
    a.message?.takeIf { it.isNotEmpty() }?.let { append(" · $it") }
}

private fun focusColor(state: String) = when (state) {
    "blocked" -> Color(0xFFFFA500)
    "working" -> Color(0xFF4CAF50)
    "error", "lost" -> Color.Red
    else -> Color.Gray
}
