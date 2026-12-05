package dev.donut

import androidx.compose.ui.platform.testTag
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import uniffi.donut_ffi.LayoutItem
import uniffi.donut_ffi.LayoutView
import uniffi.donut_ffi.WallTail
import uniffi.donut_ffi.wallColumns

private val Orange = Color(0xFFFFA500)

/**
 * The Wall (#4): every item of a `grid` layout as a small live screen, like a security-camera wall.
 * 2/3/4 columns by width (`wallColumns`, shared with iOS). Cards refresh when their item's status or
 * turn changes; the core reads each terminal at most once per 2 s however often they ask
 * (`HcHub.wallTail`). Read-only: a tap zooms to the full terminal, nothing on the wall sends input.
 */
@Composable
fun WallGrid(hub: HubController, view: LayoutView, catalogProblem: String?, modifier: Modifier, onAttach: (String) -> Unit) {
    val count = view.groups.sumOf { it.items.size }
    BoxWithConstraints(modifier.fillMaxSize().testTag("wall")) {
        val columns = wallColumns(maxWidth.value.toDouble()).toInt()
        LazyVerticalGrid(
            columns = GridCells.Fixed(columns),
            contentPadding = PaddingValues(8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            catalogProblem?.let { p ->
                item(key = "catalog-problem", span = { GridItemSpan(maxLineSpan) }) {
                    Text(p, color = Orange, style = MaterialTheme.typography.bodySmall)
                }
            }
            view.problem?.let { p ->
                item(key = "view-problem", span = { GridItemSpan(maxLineSpan) }) {
                    Text(p, style = MaterialTheme.typography.bodySmall)
                }
            }
            if (count == 0) item(key = "empty", span = { GridItemSpan(maxLineSpan) }) { Text("Nothing matches this layout") }
            view.groups.filter { it.items.isNotEmpty() }.forEach { g ->
                if (view.groups.size > 1) item(key = "g-" + g.key, span = { GridItemSpan(maxLineSpan) }) {
                    Text("${g.title} · ${g.items.size}", style = MaterialTheme.typography.labelLarge)
                }
                items(g.items, key = { g.key + "/" + it.address }) { i ->
                    WallCard(hub, i, view.tailLines) { onAttach(i.address) }
                }
            }
            if (view.truncated) item(key = "truncated", span = { GridItemSpan(maxLineSpan) }) {
                Text("Showing $count of ${view.total}", style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

/** One mini-screen; asks the core again on status/turn changes and when it says to retry. */
@Composable
private fun WallCard(hub: HubController, i: LayoutItem, lines: UInt, onOpen: () -> Unit) {
    val revision = "${i.address}|${i.state}|${i.turn}|${i.statusMs}|$lines"
    var tail by remember(i.address) { mutableStateOf<WallTail?>(null) }
    var failed by remember(i.address) { mutableStateOf<String?>(null) }
    LaunchedEffect(revision) {
        var wait: Long? = 0L
        while (isActive && wait != null) {
            wait = try {
                val t = hub.wallTail(i.address, lines)
                tail = t
                failed = null
                t.retryAfterMs?.toLong()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failed = describe(e)
                2000L
            }
            wait?.let { delay(it.coerceAtMost(60_000L)) }
        }
    }
    val screen = tail?.let { t -> if (t.lines.isEmpty()) "(blank screen)" else t.lines.joinToString("\n") } ?: failed ?: "…"
    val problem = tail?.problem ?: failed
    Card(
        onClick = onOpen,
        modifier = Modifier.fillMaxWidth().testTag("wall-card-${i.address}"),
        border = if (i.blocked) BorderStroke(2.dp, Orange) else null,
    ) {
        Column(Modifier.padding(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(8.dp).background(stateColor(i.state), CircleShape))
                Spacer(Modifier.width(6.dp))
                Text(i.name, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.labelMedium)
                i.machine?.let { Text(it, maxLines = 1, style = MaterialTheme.typography.labelSmall) }
            }
            Spacer(Modifier.height(4.dp))
            Text(
                screen,
                fontFamily = FontFamily.Monospace,
                fontSize = 9.sp,
                lineHeight = 11.sp,
                maxLines = lines.toInt(),
                minLines = lines.toInt(),
                overflow = TextOverflow.Clip,
                softWrap = false,
            )
            if (i.blocked || problem != null) {
                Text(
                    if (i.blocked) statusLine(i) else problem ?: "",
                    color = if (i.blocked) Orange else Color.Gray,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.labelSmall,
                )
            }
        }
    }
}
