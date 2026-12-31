package dev.donut.modules.files

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.donut.Accent
import dev.donut.EditorScreen
import dev.donut.describe
import dev.donut.modules.ModuleAvailability
import dev.donut.modules.ModuleContext
import dev.donut.modules.changes.WorktreeController
import kotlinx.coroutines.delay
import uniffi.donut_ffi.FileEntry
import uniffi.donut_ffi.RemoteFiles
import uniffi.donut_ffi.WorktreeStatus
import uniffi.donut_ffi.pathParent
import uniffi.donut_ffi.worktreeMark

/**
 * Files (#75): herdr-app's Files mod on the phone. The focused pane's folder over SFTP
 * ([WorkingFolder]: the focused terminal's cwd, else its space's folder, else home), with git
 * marks beside changed files and folders. Folders open in place (Up goes back), a file opens the
 * existing editor; the full browser (upload, rename, delete) is a tap away.
 */
@Composable
fun FilesModule(ctx: ModuleContext) {
    val hostId = ctx.host.id
    val working = remember(hostId) { WorkingFolder.of(hostId) }
    val worktree = remember(hostId) { WorktreeController.of(hostId) }
    val showHidden = ctx.setting("hidden") == "true"
    var home by remember(hostId) { mutableStateOf<String?>(null) }
    var browsing by remember(hostId) { mutableStateOf<String?>(null) }
    var entries by remember(hostId) { mutableStateOf<List<FileEntry>>(emptyList()) }
    var listError by remember(hostId) { mutableStateOf<String?>(null) }
    var listed by remember(hostId) { mutableStateOf<String?>(null) }
    var editing by remember(hostId) { mutableStateOf<FileEntry?>(null) }
    var sftp by remember(hostId) { mutableStateOf<RemoteFiles?>(null) }
    val followed = working.current ?: home
    val folder = browsing ?: followed

    LaunchedEffect(hostId, ctx.hub.agents.map { it.address }) { runCatching { working.refresh(ctx.hub) } }
    LaunchedEffect(followed) { browsing = null }
    LaunchedEffect(hostId, folder, ctx.hub.agents.isNotEmpty()) {
        if (home == null) home = runCatching { worktree.files(ctx.hub).home() }.getOrNull()
        val f = folder ?: return@LaunchedEffect
        while (true) {
            try {
                entries = worktree.list(ctx.hub, f)
                sftp = worktree.files(ctx.hub)
                listError = null
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                listError = describe(e); entries = emptyList()
            }
            listed = f
            worktree.load(ctx.hub, f)
            delay(10_000) // herdr-app's poll
        }
    }

    // Marks only from the status of the folder shown (another folder's would mislead).
    val marks: WorktreeStatus? = worktree.status?.takeIf { it.folder == folder && it.root != null }
    val dim = MaterialTheme.colorScheme.onSurfaceVariant

    Column(Modifier.fillMaxWidth().padding(16.dp).testTag("module.files"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            WorkingFolderPicker(working, home, "files")
            Spacer(Modifier.weight(1f))
            marks?.branch?.takeIf { it.isNotEmpty() }?.let {
                Text(shownName(it), style = MaterialTheme.typography.labelSmall, color = dim, maxLines = 1, modifier = Modifier.testTag("files.branch"))
            }
        }
        if (!ctx.status.available) ModuleAvailability(ctx)
        listError?.let { Text(it, color = Color.Red, style = MaterialTheme.typography.bodySmall) }
        if (folder == null) {
            Text("Opening files…", color = dim)
        } else {
            if (browsing != null && browsing != followed) {
                Row(Modifier.fillMaxWidth().clickable { browsing = pathParent(folder).takeIf { it != folder } }.padding(vertical = 8.dp).testTag("files.up"),
                    verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, null, Modifier.size(18.dp))
                    Spacer(Modifier.width(10.dp))
                    Text("Up · ${shownName(folder.substringAfterLast('/'))}", maxLines = 1)
                }
                HorizontalDivider()
            }
            val shown = if (showHidden) entries else entries.filter { !it.name.startsWith(".") }
            shown.forEach { e ->
                Row(
                    Modifier.fillMaxWidth().clickable {
                        if (e.isDir) browsing = e.path
                        else if (sftp != null) editing = e
                    }.padding(vertical = 8.dp).testTag("files.entry.${e.name}"),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(if (e.isDir) Icons.Default.Folder else Icons.Default.Description, null, Modifier.size(20.dp), tint = if (e.isDir) Accent else dim)
                    Spacer(Modifier.width(10.dp))
                    Text(shownName(e.name), Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    marks?.let { worktreeMark(it, e.path, e.isDir) }?.let { GitMark(it, Modifier.testTag("files.mark.${e.name}")) }
                }
                HorizontalDivider()
            }
            if (shown.isEmpty() && listed == folder && listError == null) Text("Empty folder", color = dim, style = MaterialTheme.typography.bodySmall)
            TextButton(onClick = ctx.nav.openFiles, Modifier.testTag("module.files.browser")) { Text("Open the file browser") }
        }
    }

    val files = sftp
    editing?.takeIf { files != null }?.let { entry ->
        Dialog(onDismissRequest = { editing = null }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Surface(Modifier.fillMaxSize()) { EditorScreen(files!!, entry) { editing = null } }
        }
    }
}
