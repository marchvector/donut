package dev.donut.modules.files

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.donut.HubController
import uniffi.donut_ffi.ChangeKind
import uniffi.donut_ffi.WorkFolder
import uniffi.donut_ffi.focusFolder

/**
 * The folder the Files and Changes modules follow on one host (#75), as herdr-app's Files and
 * Changes mods follow the focused pane: the focused terminal's working folder, else the first
 * space's (core `focusFolder` over `HcHub.workingFolders`). Focus is phone-local: whatever module
 * focuses a pane (Spaces, Tabs, Panes) calls [focus] with its terminal's address. The person can
 * also pick another folder; that holds until focus moves. The twin of iOS `WorkingFolder`.
 */
class WorkingFolder private constructor() {
    var focused by mutableStateOf<String?>(null); private set
    /** A folder the person chose from the list. */
    var picked by mutableStateOf<String?>(null)
    /** Every folder on offer: the herdr-app spaces' and the terminals'. */
    var folders by mutableStateOf<List<WorkFolder>>(emptyList()); private set

    /** The folder to show, or null before anything is known (a module then shows home). */
    val current: String? get() = picked ?: focusFolder(folders, focused)

    /** What the current folder is called (its space or terminal), else its last component. */
    val label: String? get() = current?.let { c -> folders.firstOrNull { it.path == c }?.label ?: c.substringAfterLast('/') }

    fun focus(address: String?) {
        if (address != focused) { focused = address; picked = null }
    }

    suspend fun refresh(hub: HubController) {
        val h = hub.hcHub ?: return
        folders = h.workingFolders()
    }

    companion object {
        private val byHost = mutableMapOf<String, WorkingFolder>()
        /** The one per host, shared by every module of the host. */
        fun of(host: String): WorkingFolder = synchronized(byHost) { byHost.getOrPut(host) { WorkingFolder() } }
        /** Forget every host's picked folder (UI tests: the app's process outlives each test). */
        fun forgetAll() = synchronized(byHost) { byHost.clear() }
    }
}

/** A name as text: newline, tab and other controls or format characters (bidi) as visible escapes. */
fun shownName(name: String): String = buildString {
    name.codePoints().forEach { c ->
        when {
            c == '\n'.code -> append("\\n")
            c == '\r'.code -> append("\\r")
            c == '\t'.code -> append("\\t")
            Character.getType(c) == Character.CONTROL.toInt() ||
                (Character.getType(c) == Character.FORMAT.toInt() && c != 0x200D) -> append("\\u{%04X}".format(c))
            else -> appendCodePoint(c)
        }
    }
}

/** The folder menu at the top of Files and Changes: what's shown, and every other folder on offer. */
@Composable
fun WorkingFolderPicker(working: WorkingFolder, fallback: String?, tag: String) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton(onClick = { open = true }, Modifier.testTag("$tag.folder").semantics { stateDescription = working.current ?: fallback ?: "" }) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Default.Folder, null, Modifier.size(18.dp))
                Text(shownName(working.label ?: fallback?.substringAfterLast('/') ?: "Home"), maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            working.folders.forEach { f ->
                DropdownMenuItem(
                    text = { Text("${f.label} · ${shownName(f.path.substringAfterLast('/'))}", maxLines = 1) },
                    leadingIcon = { Icon(if (f.path == working.current) Icons.Default.Check else Icons.Default.Folder, null) },
                    onClick = { open = false; working.picked = f.path },
                    modifier = Modifier.testTag("$tag.folder.${f.path}"),
                )
            }
            if (working.folders.isEmpty()) {
                DropdownMenuItem(text = { Text("No other folders: start an agent or open a space") }, onClick = { open = false }, enabled = false)
            }
        }
    }
}

/** herdr-app's git letters and colours: A new, D deleted, U conflict, M changed. */
@Composable
fun GitMark(mark: String, modifier: Modifier = Modifier) {
    Text(mark, modifier.semantics { contentDescription = spokenMark(mark) }, color = markColor(mark),
        fontFamily = FontFamily.Monospace, fontWeight = FontWeight.Bold, style = MaterialTheme.typography.labelMedium)
}

fun markColor(m: String): Color = when (m) {
    "A" -> Color(0xFF4CAF50)
    "D", "U" -> Color(0xFFE53935)
    else -> Color(0xFFFFA726)
}

fun spokenMark(m: String): String = when (m) {
    "A" -> "new"
    "D" -> "deleted"
    "U" -> "conflict"
    else -> "changed"
}

val ChangeKind.letter: String
    get() = when (this) {
        ChangeKind.MODIFIED -> "M"
        ChangeKind.ADDED -> "A"
        ChangeKind.DELETED -> "D"
        ChangeKind.CONFLICTED -> "U"
    }
