package dev.donut.modules.changes

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.donut.ChangesScreen
import dev.donut.DiffScreen
import dev.donut.modules.ModuleAvailability
import dev.donut.modules.ModuleContext
import dev.donut.modules.files.GitMark
import dev.donut.modules.files.WorkingFolder
import dev.donut.modules.files.WorkingFolderPicker
import dev.donut.modules.files.letter
import dev.donut.modules.files.shownName
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.donut_ffi.AgentRow
import uniffi.donut_ffi.ChangedFile
import uniffi.donut_ffi.WorktreeStatus

private val Added = Color(0xFF4CAF50)
private val Removed = Color(0xFFE53935)

/**
 * Changes (#75): herdr-app's Changes mod on the phone. The git working tree of the focused pane's
 * folder ([WorkingFolder]): changed files with their line counts, each opening its diff, and a
 * commit box (`git add -A` then `git commit`, after asking). The older per-agent view, the files
 * an agent's Claude session edited, stays one tap away under Agent edits.
 */
@Composable
fun ChangesModule(ctx: ModuleContext) {
    val hostId = ctx.host.id
    val working = remember(hostId) { WorkingFolder.of(hostId) }
    val worktree = remember(hostId) { WorktreeController.of(hostId) }
    val scope = rememberCoroutineScope()
    var agentsMode by remember(hostId) { mutableStateOf(false) }
    var home by remember(hostId) { mutableStateOf<String?>(null) }
    var text by remember(hostId) { mutableStateOf("") }
    var confirming by remember { mutableStateOf(false) }
    var diffOf by remember { mutableStateOf<Pair<String, ChangedFile>?>(null) }
    var agentOf by remember { mutableStateOf<AgentRow?>(null) }
    val folder = working.current ?: home
    val transcriptAgents = ctx.hub.agents.filter { it.hasTranscript }
    val dim = MaterialTheme.colorScheme.onSurfaceVariant

    LaunchedEffect(hostId, ctx.hub.agents.map { it.address }) { runCatching { working.refresh(ctx.hub) } }
    LaunchedEffect(hostId, folder, ctx.status.available, ctx.hub.agents.isNotEmpty()) {
        if (!ctx.status.available) return@LaunchedEffect
        if (home == null) home = runCatching { worktree.files(ctx.hub).home() }.getOrNull()
        val f = folder ?: return@LaunchedEffect
        while (true) {
            worktree.load(ctx.hub, f)
            delay(10_000) // herdr-app's poll
        }
    }

    Column(Modifier.fillMaxWidth().padding(16.dp).testTag("module.changes"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (transcriptAgents.isNotEmpty()) {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().testTag("changes.mode")) {
                SegmentedButton(!agentsMode, { agentsMode = false }, SegmentedButtonDefaults.itemShape(0, 2), Modifier.testTag("changes.mode.folder")) { Text("Folder") }
                SegmentedButton(agentsMode, { agentsMode = true }, SegmentedButtonDefaults.itemShape(1, 2), Modifier.testTag("changes.mode.agents")) { Text("Agent edits") }
            }
        }
        if (agentsMode && transcriptAgents.isNotEmpty()) {
            transcriptAgents.forEach { a ->
                Column(Modifier.fillMaxWidth().clickable { agentOf = a }.padding(vertical = 8.dp).testTag("changes.agent.${a.name}")) {
                    Text(a.name, maxLines = 1)
                    a.cwd?.let { Text(shownName(it), style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1) }
                }
                HorizontalDivider()
            }
        } else {
            Row(verticalAlignment = Alignment.CenterVertically) {
                WorkingFolderPicker(working, home, "changes")
                Spacer(Modifier.weight(1f))
                if (worktree.loading) Text("…", color = dim)
            }
            val s = worktree.statusOf(folder)
            when {
                !ctx.status.available -> ModuleAvailability(ctx)
                s != null && s.problem != null ->
                    Text(s.problem!!, color = dim, style = MaterialTheme.typography.bodySmall, modifier = Modifier.testTag("changes.problem"))
                s != null -> {
                    Summary(s)
                    if (s.files.isEmpty()) Text("No uncommitted changes", color = dim, style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.testTag("changes.clean"))
                    s.files.forEach { f ->
                        FileRow(f, Modifier.then(if (f.diffable && s.root != null) Modifier.clickable { diffOf = s.root!! to f } else Modifier)
                            .testTag("changes.file.${f.path}"))
                        HorizontalDivider()
                    }
                    if (s.truncated) Text("Showing the first ${s.files.size} changed files", color = dim, style = MaterialTheme.typography.bodySmall)
                    OutlinedTextField(text, { text = it }, Modifier.fillMaxWidth().testTag("changes.message"),
                        label = { Text("Commit message") }, maxLines = 5)
                    Button(onClick = { confirming = true }, Modifier.fillMaxWidth().testTag("changes.commit"),
                        enabled = text.isNotBlank() && s.files.isNotEmpty() && !worktree.committing) {
                        Text(if (worktree.committing) "Committing…" else "Commit")
                    }
                    worktree.outcome?.takeIf { worktree.outcomeRoot == s.root }?.let { o ->
                        Text(if (o.ok) "Committed ${o.hash ?: ""}" else "Commit failed", Modifier.testTag("changes.result"),
                            color = if (o.ok) Added else Removed, fontWeight = FontWeight.SemiBold, style = MaterialTheme.typography.bodySmall)
                        if (o.output.isNotEmpty()) Text(o.output, Modifier.testTag("changes.output"), fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.bodySmall, color = dim)
                    }
                    if (confirming) {
                        val n = s.files.size
                        AlertDialog(onDismissRequest = { confirming = false },
                            title = { Text("Commit all $n change${if (n == 1) "" else "s"}?") },
                            text = {
                                Text("Stages everything in ${shownName(s.root?.substringAfterLast('/') ?: "the repository")} (git add -A) and " +
                                    "commits it on ${shownName(s.branch.ifEmpty { "a new branch" })}.")
                            },
                            confirmButton = {
                                TextButton(onClick = {
                                    confirming = false
                                    val m = text
                                    val root = s.root
                                    val f = s.folder
                                    if (root != null) scope.launch { if (worktree.commit(ctx.hub, root, f, m)) text = "" }
                                }, Modifier.testTag("changes.confirm")) { Text("Commit $n file${if (n == 1) "" else "s"}") }
                            },
                            dismissButton = { TextButton(onClick = { confirming = false }, Modifier.testTag("changes.cancel")) { Text("Cancel") } })
                    }
                }
                worktree.error != null -> Text(worktree.error!!, color = Color.Red, style = MaterialTheme.typography.bodySmall)
                else -> Text("Loading changes…", color = dim)
            }
        }
    }

    diffOf?.let { (root, f) ->
        Dialog(onDismissRequest = { diffOf = null }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Surface(Modifier.fillMaxSize()) {
                DiffScreen(f.display.substringAfterLast('/'), f.display, key = "$root/${f.path}",
                    fetch = { worktree.diff(ctx.hub, root, f.path) }, onBack = { diffOf = null })
            }
        }
    }
    agentOf?.let { a ->
        Dialog(onDismissRequest = { agentOf = null }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Surface(Modifier.fillMaxSize()) { ChangesScreen(ctx.hub, a.address, a.name, onBack = { agentOf = null }) }
        }
    }
}

@Composable
private fun Summary(s: WorktreeStatus) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val n = s.files.size
    Row(Modifier.fillMaxWidth().testTag("changes.summary"), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(shownName(s.branch.ifEmpty { "no commits yet" }), style = MaterialTheme.typography.labelMedium, color = dim, maxLines = 1,
            modifier = Modifier.testTag("changes.branch"))
        Text("$n file${if (n == 1) "" else "s"}", style = MaterialTheme.typography.labelMedium, color = dim, modifier = Modifier.testTag("changes.count"))
        Spacer(Modifier.weight(1f))
        if (s.added > 0u) Text("+${s.added}", color = Added, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelMedium)
        if (s.removed > 0u) Text("−${s.removed}", color = Removed, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelMedium)
    }
}

@Composable
private fun FileRow(f: ChangedFile, modifier: Modifier) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val dir = f.display.substringBeforeLast('/', "")
    Row(modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        GitMark(f.kind.letter, Modifier.width(16.dp))
        Row(Modifier.weight(1f)) {
            if (dir.isNotEmpty()) Text("$dir/", color = dim, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            Text(f.display.substringAfterLast('/'), maxLines = 1)
        }
        if (f.untracked) Text("new", style = MaterialTheme.typography.labelSmall, color = dim)
        if (f.binary) Text("binary", style = MaterialTheme.typography.labelSmall, color = dim)
        if (f.added > 0u) Text("+${f.added}", color = Added, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelSmall)
        if (f.removed > 0u) Text("−${f.removed}", color = Removed, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelSmall)
    }
}
