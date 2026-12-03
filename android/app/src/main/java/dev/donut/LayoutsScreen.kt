package dev.donut

import androidx.compose.ui.platform.testTag
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import uniffi.donut_ffi.BubbleKind
import uniffi.donut_ffi.LayoutCard
import uniffi.donut_ffi.LayoutCatalog
import uniffi.donut_ffi.LayoutItem
import uniffi.donut_ffi.LayoutStyle
import uniffi.donut_ffi.LayoutView

/**
 * Layouts for one host: a picker over the built-in and user layouts (hc doc `donut.layouts`) and a
 * generic grouped renderer that draws any of them. Re-renders when the hub's agents change.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LayoutsScreen(hub: HubController, onAttach: (String) -> Unit, onBack: () -> Unit, hostId: String = "") {
    var catalog by remember { mutableStateOf<LayoutCatalog?>(null) }
    var selected by remember { mutableStateOf("agents") }
    var view by remember { mutableStateOf<LayoutView?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf(false) }
    BackHandler(onBack = onBack)

    LaunchedEffect(Unit) {
        runCatching { hub.layouts() }.onSuccess { c ->
            catalog = c
            if (c.layouts.none { it.id == selected }) c.layouts.firstOrNull()?.let { selected = it.id }
        }.onFailure { error = describe(it) }
    }
    // Re-render on a new layout and on hub events (coalesced: hub.agents changes in bursts).
    LaunchedEffect(selected, hub.agents) {
        delay(if (view?.id == selected) 1000 else 0)
        runCatching { hub.render(selected) }.onSuccess { view = it; error = null }.onFailure { error = describe(it) }
    }

    val name = catalog?.layouts?.firstOrNull { it.id == selected }?.name ?: "Layouts"
    Scaffold(topBar = {
        TopAppBar(
            title = { Text(name) },
            navigationIcon = { TextButton(onClick = onBack) { Text("Back") } },
            actions = {
                TextButton(onClick = { menu = true }, Modifier.testTag("layout-picker")) { Text("Layout") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    catalog?.layouts?.forEach { l ->
                        DropdownMenuItem(
                            text = { Text(if (l.builtin) l.name else "${l.name} · this host") },
                            onClick = { selected = l.id; view = null; menu = false },
                            trailingIcon = { if (l.id == selected) Text("✓") },
                        )
                    }
                }
            },
        )
    }) { pad ->
        view?.takeIf { it.style == LayoutStyle.FOCUS && error == null }?.let { v ->
            FocusLayoutPager(hub, hostId, v, onAttach, Modifier.padding(pad).fillMaxSize())
            return@Scaffold
        }
        // A `board` layout (Kanban) is drawn as columns, a `grid` layout as the Wall; every
        // other style as the grouped list.
        val board = view
        val wall = view?.takeIf { error == null && it.style == LayoutStyle.GRID }
        if (board != null && error == null && board.style == LayoutStyle.BOARD) {
            Column(Modifier.padding(pad)) {
                catalog?.problem?.let { p -> Text(p, Modifier.padding(16.dp, 4.dp), color = Color(0xFFFFA500)) }
                board.problem?.let { p -> Text(p, Modifier.padding(16.dp, 4.dp), style = MaterialTheme.typography.bodySmall) }
                LayoutBoard(hub, board, onAttach)
            }
        } else if (wall != null) WallGrid(hub, wall, catalog?.problem, Modifier.padding(pad), onAttach)
        else LazyColumn(Modifier.padding(pad)) {
            catalog?.problem?.let { p -> item { ListItem(headlineContent = { Text(p, color = Color(0xFFFFA500)) }) } }
            view?.problem?.let { p -> item { ListItem(headlineContent = { Text(p, style = MaterialTheme.typography.bodySmall) }) } }
            val v = view
            when {
                error != null -> item { ListItem(headlineContent = { Text(error ?: "") }) }
                v == null -> item { ListItem(headlineContent = { Text("Rendering…") }) }
                else -> {
                    if (v.groups.isEmpty()) item { ListItem(headlineContent = { Text("Nothing matches this layout") }) }
                    v.groups.forEach { g ->
                        item(key = "g-" + g.key) {
                            Row(Modifier.fillMaxWidth().padding(16.dp, 12.dp, 16.dp, 4.dp)) {
                                Text(g.title, Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
                                Text("${g.items.size}", style = MaterialTheme.typography.labelLarge)
                            }
                        }
                        if (g.items.isEmpty()) item(key = "e-" + g.key) {
                            Text("Empty", Modifier.padding(horizontal = 16.dp), style = MaterialTheme.typography.bodySmall)
                        }
                        items(g.items, key = { g.key + "/" + it.address }) { i ->
                            LayoutCardItem(hub, i, v.card, v.tailLines, pinned = FocusPins.isPinned(hostId, i.address),
                                onPin = { FocusPins.toggle(hostId, i.address, i.name) }.takeIf { hostId.isNotEmpty() }) { onAttach(i.address) }
                        }
                    }
                    if (v.truncated) item {
                        Text("Showing ${v.groups.sumOf { it.items.size }} of ${v.total}", Modifier.padding(16.dp),
                            style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
    }
}

/** One item, drawn as the layout's card asks; tail/chat read lazily and again when it changes. */
@Composable
private fun LayoutCardItem(hub: HubController, i: LayoutItem, card: LayoutCard, tailLines: UInt, pinned: Boolean = false,
                           onPin: (() -> Unit)? = null, onOpen: () -> Unit) {
    val revision = "${i.address}|${i.state}|${i.turn}|${i.statusMs}"
    var detail by remember(i.address) { mutableStateOf<String?>(null) }
    if (card == LayoutCard.TAIL || (card == LayoutCard.CHAT && i.hasTranscript)) {
        LaunchedEffect(revision) {
            detail = if (card == LayoutCard.TAIL) {
                hub.screenTail(i.address, tailLines) ?: "Couldn't read the screen."
            } else {
                runCatching { hub.transcript(i.address) }.getOrNull()
                    ?.lastOrNull { it.kind != BubbleKind.TOOL }?.text ?: "Couldn't read the conversation."
            }
        }
    }
    val sub = when (card) {
        LayoutCard.STATUS -> statusLine(i)
        LayoutCard.METRICS -> metricsLine(i)
        LayoutCard.TAIL -> detail ?: "…"
        LayoutCard.CHAT -> if (i.hasTranscript) detail ?: "…" else statusLine(i)
    }
    ListItem(
        leadingContent = { Box(Modifier.size(10.dp).background(stateColor(i.state), CircleShape)) },
        headlineContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(i.name, Modifier.weight(1f, fill = false), maxLines = 1)
                i.machine?.let { Text("  $it", style = MaterialTheme.typography.labelSmall) }
                i.branch?.let {
                    Text("  ⎇ $it", style = MaterialTheme.typography.labelSmall, fontFamily = FontFamily.Monospace,
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        },
        supportingContent = {
            if (card == LayoutCard.TAIL) Text(sub, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall,
                maxLines = tailLines.toInt())
            else Text(sub, maxLines = if (card == LayoutCard.CHAT) 4 else 1)
        },
        trailingContent = if (onPin == null) null else { { TextButton(onClick = onPin) { Text(if (pinned) "Unpin" else "Pin") } } },
        modifier = Modifier.clickable(onClick = onOpen),
    )
}

internal fun statusLine(i: LayoutItem) = buildString {
    append(if (i.blocked) "blocked · ${i.blockedKind ?: "needs input"}" else i.state)
    i.message?.takeIf { it.isNotEmpty() }?.let { append(" · $it") }
}

internal fun metricsLine(i: LayoutItem) = buildString {
    append("${i.state} · turn ${i.turn}")
    i.statusMs?.let { ms ->
        val s = (System.currentTimeMillis() - ms.toLong()).coerceAtLeast(0) / 1000
        append(" · ").append(when { s < 60 -> "now"; s < 3600 -> "${s / 60}m ago"; s < 86400 -> "${s / 3600}h ago"; else -> "${s / 86400}d ago" })
    }
}

internal fun stateColor(state: String) = when (state) {
    "blocked" -> Color(0xFFFFA500)
    "working" -> Color(0xFF4CAF50)
    "error", "lost" -> Color.Red
    else -> Color.Gray
}
