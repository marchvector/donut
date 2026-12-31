package dev.donut

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import uniffi.donut_ffi.AgentChanges
import uniffi.donut_ffi.DiffLine
import uniffi.donut_ffi.DiffLineKind
import uniffi.donut_ffi.DiffStatus
import uniffi.donut_ffi.EditedFile
import uniffi.donut_ffi.FileDiff
import uniffi.donut_ffi.SyntaxKind
import uniffi.donut_ffi.SyntaxSpan

/**
 * What an agent changed: files its Claude session edited (newest first); tap one for its
 * uncommitted `git diff`. Read-only: nothing here commits, stages or reverts.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChangesScreen(hub: HubController, address: String, agentName: String, onBack: () -> Unit) {
    var changes by remember(address) { mutableStateOf<AgentChanges?>(null) }
    var error by remember(address) { mutableStateOf<String?>(null) }
    var open by remember(address) { mutableStateOf<EditedFile?>(null) }
    var reload by remember { mutableStateOf(0) }

    open?.let { f -> DiffScreen(hub, f, onBack = { open = null }); return }
    BackHandler(onBack = onBack)
    LaunchedEffect(address, reload) {
        runCatching { hub.changes(address) }.onSuccess { changes = it; error = null }.onError { error = describe(it) }
    }

    Scaffold(topBar = {
        AdaptiveTopBar(title = "Changes · $agentName", navigation = BarAction("Back", onClick = onBack),
            actions = listOf(BarAction("Refresh") { reload++ }))
    }) { pad ->
        LazyColumn(Modifier.padding(pad)) {
            error?.let { e -> item { ListItem(headlineContent = { Text(e) }) } }
            val c = changes
            when {
                c == null && error == null -> item { ListItem(headlineContent = { Text("Reading the session…") }) }
                c != null -> {
                    if (c.files.isEmpty()) item { ListItem(headlineContent = { Text("No file edits in this session yet.") }) }
                    items(c.files, key = { it.path }) { f ->
                        val name = f.display.substringAfterLast('/')
                        ListItem(
                            headlineContent = { Text(name, fontFamily = FontFamily.Monospace, maxLines = 1) },
                            supportingContent = {
                                Text("${f.display} · ${f.edits} edit${if (f.edits == 1u) "" else "s"} · ${f.lastTool}", maxLines = 1)
                            },
                            modifier = Modifier.clickable { open = f },
                        )
                    }
                    if (c.truncated) item {
                        Text("Only the recent part of the session was read; older edits may be missing.",
                            Modifier.padding(16.dp), style = MaterialTheme.typography.bodySmall, color = Color.Gray)
                    }
                }
            }
        }
    }
}

@Composable
private fun DiffScreen(hub: HubController, file: EditedFile, onBack: () -> Unit) =
    DiffScreen(file.display.substringAfterLast('/'), file.display, key = file.path, fetch = { hub.fileDiff(file.path) }, onBack = onBack)

/** One file's diff, from an agent's edits or the Changes module's folder (#75). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun DiffScreen(title: String, subtitle: String, key: String, fetch: suspend () -> FileDiff, onBack: () -> Unit) {
    var diff by remember(key) { mutableStateOf<FileDiff?>(null) }
    var error by remember(key) { mutableStateOf<String?>(null) }
    var reload by remember { mutableStateOf(0) }
    BackHandler(onBack = onBack)
    LaunchedEffect(key, reload) {
        runCatching { fetch() }.onSuccess { diff = it; error = null }.onError { error = describe(it) }
    }
    val hscroll = rememberScrollState()

    Scaffold(Modifier.testTag("diff.screen"), topBar = {
        AdaptiveTopBar(title = title, navigation = BarAction("Back", onClick = onBack),
            actions = listOf(BarAction("Refresh") { reload++ }))
    }) { pad ->
        LazyColumn(Modifier.padding(pad).fillMaxSize()) {
            error?.let { e -> item { ListItem(headlineContent = { Text(e) }) } }
            val d = diff
            if (d == null && error == null) item { ListItem(headlineContent = { Text("Running git diff…") }) }
            if (d != null) {
                item { DiffHeader(subtitle, d) }
                d.hunks.forEachIndexed { hi, h ->
                    item(key = "h$hi") {
                        Text(h.header, Modifier.fillMaxWidth().background(Color(0x1400BCD4)).padding(8.dp, 4.dp),
                            fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = Color(0xFF00ACC1))
                    }
                    items(h.lines.size, key = { "h$hi-$it" }) { li -> DiffLineRow(h.lines[li], hscroll) }
                }
            }
        }
    }
}

@Composable
private fun DiffHeader(subtitle: String, d: FileDiff) {
    Column(Modifier.padding(12.dp, 8.dp)) {
        Text(subtitle, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = Color.Gray)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(statusText(d.status), fontWeight = FontWeight.Bold, style = MaterialTheme.typography.bodySmall)
            if (d.added > 0u) Text("+${d.added}", color = Color(0xFF4CAF50), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
            if (d.removed > 0u) Text("−${d.removed}", color = Color(0xFFE53935), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
            if (d.binary) Text("binary", style = MaterialTheme.typography.bodySmall, color = Color.Gray)
            if (d.truncated) Text("cut short", style = MaterialTheme.typography.bodySmall, color = Color(0xFFFFA500))
        }
        d.note?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = Color.Gray) }
    }
}

private fun statusText(s: DiffStatus) = when (s) {
    DiffStatus.MODIFIED -> "Modified"
    DiffStatus.ADDED -> "New file"
    DiffStatus.DELETED -> "Deleted"
    DiffStatus.RENAMED -> "Renamed"
    DiffStatus.UNCHANGED -> "No uncommitted changes"
    DiffStatus.UNAVAILABLE -> "No diff"
}

/** One numbered line; all rows share `hscroll` so long lines scroll sideways together. */
@Composable
private fun DiffLineRow(l: DiffLine, hscroll: androidx.compose.foundation.ScrollState) {
    val bg = when (l.kind) {
        DiffLineKind.ADDED -> Color(0x244CAF50)
        DiffLineKind.REMOVED -> Color(0x24E53935)
        else -> Color.Transparent
    }
    val marker = when (l.kind) { DiffLineKind.ADDED -> "+"; DiffLineKind.REMOVED -> "−"; else -> " " }
    val style = MaterialTheme.typography.bodySmall
    Row(Modifier.fillMaxWidth().background(bg)) {
        Text((l.oldLine?.toString() ?: "").padStart(5) + (l.newLine?.toString() ?: "").padStart(5) + " $marker ",
            fontFamily = FontFamily.Monospace, style = style, color = Color.Gray)
        Text(colored(l.spans), Modifier.horizontalScroll(hscroll), fontFamily = FontFamily.Monospace, style = style, softWrap = false)
    }
}

/** Plain styled text only: spans become colours, never links. */
@Composable
private fun colored(spans: List<SyntaxSpan>): AnnotatedString {
    val plain = MaterialTheme.colorScheme.onSurface
    return buildAnnotatedString {
        spans.forEach { s ->
            val c = when (s.kind) {
                SyntaxKind.PLAIN -> plain
                SyntaxKind.KEYWORD -> Color(0xFFAB47BC)
                SyntaxKind.STR -> Color(0xFFFF9800)
                SyntaxKind.COMMENT -> Color.Gray
                SyntaxKind.NUMBER -> Color(0xFF42A5F5)
            }
            withStyle(SpanStyle(color = c)) { append(s.text) }
        }
    }
}
