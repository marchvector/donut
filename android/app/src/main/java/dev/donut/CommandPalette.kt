package dev.donut

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.*
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import uniffi.donut_ffi.PaletteEntry
import uniffi.donut_ffi.isValidAddress
import uniffi.donut_ffi.paletteRank

/** Most entries shown; the ranking sees them all. */
private const val SHOWN = 50

/**
 * Ctrl+Shift+K (or Meta+K): type to jump to a session, host or agent, or run an action
 * (ios/Donut/Window/CommandPalette.swift). Ranking is the core's `paletteRank`; agent names and
 * session titles come from the host and are cut short and shown as plain text only.
 */
@Composable
fun CommandPalette(w: WindowModel, store: HostStore, hub: HubController?, hubHostId: String?, onDismiss: () -> Unit) {
    val items = paletteItems(w, store, hub, hubHostId)
    var query by remember { mutableStateOf("") }
    var highlighted by remember { mutableIntStateOf(0) }
    val ranked = paletteRank(query, items.map { PaletteEntry(it.title, it.subtitle) })
        .map { it.toInt() }.filter { it < items.size }.map { items[it] }
    val top = minOf(ranked.size, SHOWN)
    val focus = remember { FocusRequester() }
    val list = rememberLazyListState()
    fun pick(item: PaletteItem) { onDismiss(); item.run() }
    fun pickHighlighted() { ranked.getOrNull(highlighted)?.let(::pick) }
    LaunchedEffect(query) { highlighted = 0 }
    LaunchedEffect(highlighted) { if (top > 0) list.animateScrollToItem(highlighted.coerceIn(0, top - 1)) }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.widthIn(max = 560.dp).fillMaxWidth(0.92f).heightIn(max = 520.dp), shape = RoundedCornerShape(16.dp),
            tonalElevation = 6.dp) {
            Column(Modifier.padding(12.dp)) {
                Text("Go to…", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(4.dp, 0.dp, 4.dp, 8.dp))
                OutlinedTextField(
                    query, { query = it },
                    Modifier.fillMaxWidth().focusRequester(focus).testTag("palette.query").onPreviewKeyEvent { e ->
                        if (e.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                        when (e.key) {
                            Key.DirectionDown -> { highlighted = minOf(highlighted + 1, maxOf(top - 1, 0)); true }
                            Key.DirectionUp -> { highlighted = maxOf(highlighted - 1, 0); true }
                            Key.Enter, Key.NumPadEnter -> { pickHighlighted(); true }
                            Key.Escape -> { onDismiss(); true }
                            else -> false
                        }
                    },
                    placeholder = { Text("Hosts, sessions, agents, actions") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { pickHighlighted() }),
                )
                // Inside the dialog: its content composes in the dialog's own window, a frame or so
                // after the palette, and the requester is attached only once the field is. Asked from
                // outside, the request failed and nothing had focus, so a hardware keyboard typed into
                // nothing and the arrows, Enter and Escape never reached the field.
                LaunchedEffect(focus) { focus.requestFocus() }
                Spacer(Modifier.height(8.dp))
                if (ranked.isEmpty()) Text("Nothing matches", Modifier.padding(8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
                LazyColumn(state = list) {
                    itemsIndexed(ranked.take(SHOWN), key = { _, it -> it.id }) { i, item ->
                        Column(Modifier.fillMaxWidth()
                            .background(if (i == highlighted) Accent.copy(alpha = 0.25f) else androidx.compose.ui.graphics.Color.Transparent, RoundedCornerShape(8.dp))
                            .clickable { pick(item) }.testTag("palette.item.$i").padding(horizontal = 12.dp, vertical = 8.dp)) {
                            Text(item.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(item.subtitle, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }
        }
    }
}

class PaletteItem(val id: String, val title: String, val subtitle: String, val run: () -> Unit)

/** Untrusted text (a remote title, an agent's name) on one line, cut short. */
private fun short(s: String) = s.filter { !it.isISOControl() }.take(80)

private fun paletteItems(w: WindowModel, store: HostStore, hub: HubController?, hubHostId: String?): List<PaletteItem> {
    val out = mutableListOf<PaletteItem>()
    w.sessions.sessions.forEachIndexed { i, s ->
        out += PaletteItem("s:${s.id}", "Switch to ${short(s.label)}", s.host.name + if (i < 9) " · Ctrl+Shift+${i + 1}" else "") { w.show(s) }
    }
    if (store.hosts.isNotEmpty()) out += PaletteItem("fleet", "Fleet", "Every saved host") { w.openFleet() }
    for (h in store.hosts) {
        val id = h.id
        out += PaletteItem("h:$id", "Open ${h.name}", h.subtitle) { w.openHost(id) }
        out += PaletteItem("n:$id", "New shell on ${h.name}", h.subtitle + " · Ctrl+Shift+T") { w.newShell(id) }
        out += PaletteItem("f:$id", "Files on ${h.name}", h.subtitle) { w.openFiles(id) }
        // Agents of the open host's live feed (the one hub this window keeps).
        if (hub != null && hubHostId == id && hub.phase == HubPhase.Live) {
            for (a in hub.agents) {
                if (!isValidAddress(a.address)) continue
                val address = a.address
                val name = short(a.name)
                out += PaletteItem("a:$id:$address", "Attach $name", "${h.name} · $address · ${short(a.state)}") {
                    w.openTerminal(h, hub.attachCommand(address))
                }
            }
        }
    }
    return out
}
