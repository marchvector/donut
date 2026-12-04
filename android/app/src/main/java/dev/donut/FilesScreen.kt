package dev.donut

import androidx.compose.ui.platform.testTag
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import uniffi.donut_ffi.FileEntry
import uniffi.donut_ffi.RemoteFiles
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.pathJoin
import uniffi.donut_ffi.pathParent

/** SFTP browser + text editor for one host. Back walks up folders, then closes. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun FilesScreen(host: Host, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var ssh by remember { mutableStateOf<SshSession?>(null) }
    var files by remember { mutableStateOf<RemoteFiles?>(null) }
    var home by remember { mutableStateOf<String?>(null) }
    var path by remember { mutableStateOf<String?>(null) }
    var entries by remember { mutableStateOf<List<FileEntry>>(emptyList()) }
    var error by remember { mutableStateOf<String?>(null) }
    var editing by remember { mutableStateOf<FileEntry?>(null) }
    var naming by remember { mutableStateOf<Pair<String, FileEntry?>?>(null) } // ("new"|"rename", entry)

    suspend fun load() {
        val f = files ?: return; val p = path ?: return
        try { entries = f.list(p); error = null } catch (e: Exception) { error = describe(e) }
    }
    suspend fun run(op: suspend () -> Unit) { try { op(); load() } catch (e: Exception) { error = describe(e) } }

    LaunchedEffect(host.id) {
        try {
            val s = SshSession.connect(host.target, KeystoreSigner.loadOrCreate()); ssh = s
            val f = s.openFiles(); files = f
            home = f.home(); path = home; load()
        } catch (e: Exception) { error = describe(e) }
    }
    DisposableEffect(Unit) { onDispose { scope.launch { ssh?.disconnect() } } }
    LaunchedEffect(path) { load() }

    val upload = rememberLauncherForActivityResult(ActivityResultContracts.GetMultipleContents()) { uris: List<Uri> ->
        scope.launch {
            for (u in uris) run {
                val name = u.lastPathSegment?.substringAfterLast('/') ?: "upload"
                val bytes = context.contentResolver.openInputStream(u)!!.use { it.readBytes() }
                files?.write(pathJoin(path!!, name), bytes)
            }
        }
    }

    editing?.let { e -> EditorScreen(files!!, e) { editing = null }; return }

    BackHandler { val p = path; if (p != null && p != "/" && p != home) path = pathParent(p) else onClose() }

    Scaffold(topBar = {
        TopAppBar(title = { Text(path?.substringAfterLast('/')?.ifEmpty { "/" } ?: "Files", maxLines = 1) },
            navigationIcon = { TextButton(onClick = onClose) { Text("Close") } },
            actions = {
                TextButton(onClick = { naming = "new" to null }) { Text("New folder") }
                TextButton(onClick = { upload.launch("*/*") }) { Text("Upload") }
            })
    }) { pad ->
        LazyColumn(Modifier.padding(pad)) {
            error?.let { item { Text(it, Modifier.padding(16.dp), color = Color.Red) } }
            items(entries, key = { it.path }) { e ->
                var menu by remember { mutableStateOf(false) }
                Box {
                    ListItem(
                        leadingContent = { Icon(if (e.isDir) Icons.Default.Folder else Icons.Default.Description, null) },
                        headlineContent = { Text(e.name, maxLines = 1) },
                        supportingContent = { if (!e.isDir) Text("${e.size} bytes") },
                        modifier = Modifier.combinedClickable(
                            onClick = { if (e.isDir) path = e.path else editing = e },
                            onLongClick = { menu = true }),
                    )
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        DropdownMenuItem(text = { Text("Rename") }, onClick = { menu = false; naming = "rename" to e })
                        DropdownMenuItem(text = { Text("Delete") }, onClick = { menu = false; scope.launch { run { files?.remove(e.path) } } })
                    }
                }
            }
        }
    }

    naming?.let { (kind, target) ->
        var name by remember(kind, target) { mutableStateOf(target?.name ?: "") }
        AlertDialog(onDismissRequest = { naming = null },
            title = { Text(if (kind == "new") "New folder" else "Rename") },
            text = { OutlinedTextField(name, { name = it }, singleLine = true) },
            confirmButton = { TextButton(enabled = name.isNotBlank() && '/' !in name, onClick = {
                naming = null
                scope.launch { run {
                    val dest = pathJoin(path!!, name.trim())
                    if (kind == "new") files?.mkdir(dest) else files?.rename(target!!.path, dest)
                } }
            }) { Text("OK") } },
            dismissButton = { TextButton(onClick = { naming = null }) { Text("Cancel") } })
    }
}

/** Plain-text editor; saves atomically and warns if the host changed the file meanwhile. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun EditorScreen(files: RemoteFiles, entry: FileEntry, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var text by remember { mutableStateOf<String?>(null) }
    var original by remember { mutableStateOf("") }
    var opened by remember { mutableStateOf<UInt?>(null) }
    /**
     * The file the editor really opened (symlinks followed), as on iOS: a save goes there, and
     * only while the path still leads there, so a link re-pointed mid-edit can't redirect it.
     * (A plain `write` replaced the link itself with a regular file.)
     */
    var openedTarget by remember { mutableStateOf<String?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var conflict by remember { mutableStateOf(false) }
    var saveError by remember { mutableStateOf<String?>(null) }
    BackHandler(onBack = onClose)

    LaunchedEffect(entry.path) {
        try {
            // Resolve first and read that file, so what is shown is what a save would replace.
            val target = runCatching { files.realPath(entry.path) }.onError { }.getOrDefault(entry.path)
            val bytes = files.read(target)
            opened = runCatching { files.stat(target).modified }.onError { }.getOrNull()
            openedTarget = target
            if (bytes.contains(0)) message = "Not a text file" else { text = bytes.decodeToString(); original = text!! }
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            message = describe(e)
        }
    }

    suspend fun save(force: Boolean) {
        try {
            val now = runCatching { files.stat(entry.path).modified }.onError { }.getOrNull()
            if (!force && opened != null && now != null && now != opened) { conflict = true; return }
            files.writeOpened(entry.path, openedTarget ?: entry.path, text!!.encodeToByteArray())
            original = text!!; opened = runCatching { files.stat(entry.path).modified }.onError { }.getOrNull()
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            // Said in a dialog, keeping the text: `message` only shows while nothing is loaded, so
            // a failed save (a re-pointed link, a lost connection) used to say nothing at all.
            saveError = describe(e)
        }
    }

    Scaffold(topBar = {
        TopAppBar(title = { Text(entry.name + if (text != null && text != original) " •" else "") },
            navigationIcon = { TextButton(onClick = onClose) { Text("Back") } },
            actions = { TextButton(enabled = text != null && text != original, onClick = { scope.launch { save(false) } }, modifier = Modifier.testTag("editor.save")) { Text("Save") } })
    }) { pad ->
        Box(Modifier.padding(pad).fillMaxSize().padding(8.dp)) {
            val t = text
            if (t == null) Text(message ?: "Loading…")
            // Copy and Cut from a remote file are marked sensitive (#35): no clipboard preview.
            else CompositionLocalProvider(LocalClipboardManager provides remember {
                SensitiveClipboardManager(context.getSystemService(android.content.ClipboardManager::class.java), "file")
            }) {
                BasicTextField(t, { text = it }, Modifier.fillMaxSize().testTag("editor"),
                    textStyle = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 13.sp, color = Color.White),
                    cursorBrush = SolidColor(Accent))
            }
        }
    }
    if (conflict) AlertDialog(onDismissRequest = { conflict = false },
        title = { Text("Changed on the host") }, text = { Text("${entry.name} was modified after you opened it.") },
        confirmButton = { TextButton(onClick = { conflict = false; scope.launch { save(true) } }) { Text("Overwrite") } },
        dismissButton = { TextButton(onClick = { conflict = false }) { Text("Cancel") } })
    saveError?.let { why ->
        AlertDialog(onDismissRequest = { saveError = null }, title = { Text("Save failed") }, text = { Text(why) },
            confirmButton = { TextButton(onClick = { saveError = null }) { Text("OK") } })
    }
}
