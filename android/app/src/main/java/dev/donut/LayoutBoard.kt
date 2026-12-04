package dev.donut

import androidx.compose.ui.platform.testTag
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.snapping.rememberSnapFlingBehavior
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.min
import uniffi.donut_ffi.LayoutCard
import uniffi.donut_ffi.LayoutGroup
import uniffi.donut_ffi.LayoutItem
import uniffi.donut_ffi.LayoutView

private val Attention = Color(0xFFFFA500)

/**
 * The `board` style (Kanban, #3): a layout's groups as columns in a sideways-scrolling row that
 * snaps to a column. The group the core marks for attention (Blocked) is drawn apart. Tap a card to
 * attach; long-press to peek at its screen.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LayoutBoard(hub: HubController, view: LayoutView, onAttach: (String) -> Unit) {
    var peeking by remember { mutableStateOf<LayoutItem?>(null) }
    val state = rememberLazyListState()
    BoxWithConstraints(Modifier.fillMaxSize().testTag("layout-board")) {
        val width = min(maxWidth * 0.82f, 340.dp)
        Column {
            LazyRow(
                Modifier.weight(1f),
                state = state,
                flingBehavior = rememberSnapFlingBehavior(state),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                items(view.groups, key = { it.key }) { g ->
                    BoardColumn(hub, view, g, Modifier.width(width).fillMaxHeight(), onAttach) { peeking = it }
                }
            }
            if (view.truncated) {
                Text("Showing ${view.groups.sumOf { it.items.size }} of ${view.total}", Modifier.padding(12.dp, 4.dp),
                    style = MaterialTheme.typography.bodySmall)
            }
        }
    }
    peeking?.let { i ->
        var text by remember(i.address) { mutableStateOf("…") }
        LaunchedEffect(i.address) { text = hub.peek(i.address) }
        ModalBottomSheet(onDismissRequest = { peeking = null }) {
            Row(Modifier.padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(i.name, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium, maxLines = 1)
                TextButton(onClick = { peeking = null; onAttach(i.address) }) { Text("Open") }
            }
            Text(text, Modifier.padding(16.dp).verticalScroll(rememberScrollState()), fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.bodySmall)
        }
    }
}

@Composable
private fun BoardColumn(
    hub: HubController, view: LayoutView, g: LayoutGroup, modifier: Modifier,
    onAttach: (String) -> Unit, onPeek: (LayoutItem) -> Unit,
) {
    val shape = RoundedCornerShape(14.dp)
    val tint = if (g.attention) Attention else Color.Gray
    Column(
        modifier
            .testTag("board-column-${g.key}")
            .background(tint.copy(alpha = if (g.attention) 0.12f else 0.08f), shape)
            .border(BorderStroke(if (g.attention) 2.dp else 1.dp, tint.copy(alpha = if (g.attention) 0.8f else 0.25f)), shape)
            .padding(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (g.attention) Text("! ", color = Attention, fontWeight = FontWeight.Bold)
            Text(g.title, Modifier.weight(1f), style = MaterialTheme.typography.titleSmall,
                color = if (g.attention) Attention else Color.Unspecified)
            Text("${g.items.size}", style = MaterialTheme.typography.labelLarge)
        }
        Spacer(Modifier.height(8.dp))
        if (g.items.isEmpty()) {
            Text(if (g.attention) "Nothing needs you" else "Empty", Modifier.fillMaxWidth().padding(vertical = 24.dp),
                style = MaterialTheme.typography.bodySmall)
        }
        LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items(g.items, key = { it.address }) { i ->
                BoardCard(hub, i, view.card, view.tailLines, g.attention, onOpen = { onAttach(i.address) }, onPeek = { onPeek(i) })
            }
        }
    }
}

/** Name plus the layout's card line: for Kanban, the last non-blank screen line. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun BoardCard(
    hub: HubController, i: LayoutItem, card: LayoutCard, tailLines: UInt, attention: Boolean,
    onOpen: () -> Unit, onPeek: () -> Unit,
) {
    val revision = "${i.address}|${i.state}|${i.turn}|${i.statusMs}"
    var tail by remember(i.address) { mutableStateOf<String?>(null) }
    if (card == LayoutCard.TAIL) {
        LaunchedEffect(revision) { tail = hub.screenTail(i.address, tailLines) ?: "Couldn't read the screen." }
    }
    val shape = RoundedCornerShape(10.dp)
    Column(
        Modifier.fillMaxWidth()
            .testTag("board-card-${i.address}")
            .background(MaterialTheme.colorScheme.surfaceVariant, shape)
            .then(if (attention) Modifier.border(1.dp, Attention.copy(alpha = 0.6f), shape) else Modifier)
            .combinedClickable(onClick = onOpen, onLongClick = onPeek)
            .padding(10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(9.dp).background(stateColor(i.state), CircleShape))
            Spacer(Modifier.width(8.dp))
            Text(i.name, Modifier.weight(1f, fill = false), maxLines = 1)
            i.machine?.let { Text("  $it", style = MaterialTheme.typography.labelSmall) }
        }
        when (card) {
            LayoutCard.TAIL -> Text(tail ?: "…", fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall,
                maxLines = tailLines.toInt())
            LayoutCard.METRICS -> Text(metricsLine(i), style = MaterialTheme.typography.bodySmall, maxLines = 1)
            else -> Text(statusLine(i), style = MaterialTheme.typography.bodySmall, maxLines = 1)
        }
        if (i.blocked) {
            Text(i.blockedKind ?: "needs input", color = Attention, fontWeight = FontWeight.Bold,
                style = MaterialTheme.typography.labelSmall)
        }
    }
}
