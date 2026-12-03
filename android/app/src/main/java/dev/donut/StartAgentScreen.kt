package dev.donut

import androidx.compose.ui.platform.testTag
import android.app.Activity
import android.content.Intent
import android.speech.RecognizerIntent
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import uniffi.donut_ffi.AgentTemplate
import uniffi.donut_ffi.FileEntry
import uniffi.donut_ffi.RemoteFiles
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.StartAgentSpec
import uniffi.donut_ffi.StartedAgent
import uniffi.donut_ffi.pathParent

/**
 * Start an agent from the phone: a template from hc `templates.list`, a folder browsed over SFTP,
 * a typed or dictated first prompt, then `terminal.run`. The new agent reaches the dashboard via
 * hc's own events; [onStarted] opens it in a tab.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun StartAgentScreen(hub: HubController, host: Host, onStarted: (StartedAgent) -> Unit, onBack: () -> Unit) {
    val scope = rememberCoroutineScope()
    var templates by remember { mutableStateOf<List<AgentTemplate>>(emptyList()) }
    var templatesProblem by remember { mutableStateOf<String?>(null) }
    var template by remember { mutableStateOf<String?>(null) } // null: plain Claude
    var cwd by remember { mutableStateOf<String?>(null) } // null: hc's default
    var name by remember { mutableStateOf("") }
    var prompt by remember { mutableStateOf("") }
    var menu by remember { mutableStateOf(false) }
    var picking by remember { mutableStateOf(false) }
    var launching by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val selected = templates.firstOrNull { it.name == template }

    val speech = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        if (r.resultCode == Activity.RESULT_OK) {
            r.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.let { said ->
                prompt += (if (prompt.isEmpty() || prompt.endsWith(' ') || prompt.endsWith('\n')) "" else " ") + said
            }
        }
    }

    LaunchedEffect(Unit) {
        runCatching { hub.templates() }
            .onSuccess { templates = it.templates; templatesProblem = it.problem }
            .onFailure { templatesProblem = describe(it) }
    }

    if (picking) {
        FolderPicker(host, onPick = { cwd = it; picking = false }, onBack = { picking = false })
        return
    }
    BackHandler(enabled = !launching, onBack = onBack)

    Scaffold(topBar = {
        TopAppBar(title = { Text("Start agent") },
            navigationIcon = { TextButton(enabled = !launching, onClick = onBack) { Text("Cancel") } },
            actions = {
                if (launching) CircularProgressIndicator(Modifier.size(24.dp).padding(end = 8.dp))
                else TextButton(enabled = selected?.error == null, modifier = Modifier.testTag("start.launch"), onClick = {
                    launching = true
                    scope.launch {
                        try {
                            val spec = StartAgentSpec(template, cwd, prompt, name.trim().ifEmpty { null })
                            onStarted(hub.startAgent(spec))
                        } catch (e: Exception) {
                            error = describe(e)
                        } finally {
                            launching = false
                        }
                    }
                }) { Text("Launch") }
            })
    }) { pad ->
        Column(Modifier.padding(pad).padding(16.dp).verticalScroll(rememberScrollState()).imePadding(),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ExposedDropdownMenuBox(expanded = menu, onExpandedChange = { menu = it }) {
                OutlinedTextField(
                    value = template ?: "Claude (no template)", onValueChange = {}, readOnly = true,
                    label = { Text("Template") },
                    trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(menu) },
                    modifier = Modifier.menuAnchor().fillMaxWidth().testTag("start.template"),
                )
                ExposedDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text("Claude (no template)") }, onClick = { template = null; menu = false })
                    templates.forEach { t ->
                        DropdownMenuItem(
                            text = { Text(if (t.error == null) t.name else "${t.name} (unusable)") },
                            onClick = { template = t.name; menu = false },
                        )
                    }
                }
            }
            selected?.let { t ->
                if (t.description.isNotEmpty()) Text(t.description, style = MaterialTheme.typography.bodySmall)
                val err = t.error
                if (err != null) Text(err, color = Color(0xFFFFA500), style = MaterialTheme.typography.bodySmall)
                else if (t.command.isNotEmpty()) Text(t.command, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
            }
            templatesProblem?.let { Text(it, color = Color(0xFFFFA500), style = MaterialTheme.typography.bodySmall) }

            ListItem(
                leadingContent = { Icon(Icons.Default.Folder, null) },
                headlineContent = { Text("Folder") },
                supportingContent = { Text(cwd ?: "Default", fontFamily = FontFamily.Monospace, maxLines = 2) },
                modifier = Modifier.testTag("start.folder").clickable { picking = true },
            )
            OutlinedTextField(name, { name = it }, Modifier.fillMaxWidth().testTag("start.name"), label = { Text("Name (optional)") }, singleLine = true)
            OutlinedTextField(prompt, { prompt = it }, Modifier.fillMaxWidth().heightIn(min = 140.dp).testTag("start.prompt"), label = { Text("First prompt") })
            Row(verticalAlignment = Alignment.CenterVertically) {
                FilledTonalIconButton(onClick = {
                    speech.launch(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                        .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
                        .putExtra(RecognizerIntent.EXTRA_PROMPT, "Dictate the first prompt"))
                }) { Icon(Icons.Default.Mic, "Dictate") }
            }
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        }
    }
}

/** Folders only, over its own SFTP connection; starts at home, "Use this folder" picks. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun FolderPicker(host: Host, onPick: (String) -> Unit, onBack: () -> Unit) {
    val scope = rememberCoroutineScope()
    var ssh by remember { mutableStateOf<SshSession?>(null) }
    var files by remember { mutableStateOf<RemoteFiles?>(null) }
    var path by remember { mutableStateOf<String?>(null) }
    var folders by remember { mutableStateOf<List<FileEntry>>(emptyList()) }
    var error by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(host.id) {
        try {
            val s = SshSession.connect(host.target, KeystoreSigner.loadOrCreate()); ssh = s
            val f = s.openFiles(); files = f
            path = f.home()
        } catch (e: Exception) { error = describe(e) }
    }
    DisposableEffect(Unit) { onDispose { scope.launch { ssh?.disconnect() } } }
    LaunchedEffect(path) {
        val f = files ?: return@LaunchedEffect; val p = path ?: return@LaunchedEffect
        try { folders = f.list(p).filter { it.isDir && !it.name.startsWith(".") }; error = null } catch (e: Exception) { error = describe(e) }
    }
    BackHandler { val p = path; if (p != null && p != "/") path = pathParent(p) else onBack() }

    Scaffold(topBar = {
        TopAppBar(title = { Text(path?.substringAfterLast('/')?.ifEmpty { "/" } ?: "Files", maxLines = 1) },
            navigationIcon = { TextButton(onClick = onBack) { Text("Close") } })
    }) { pad ->
        LazyColumn(Modifier.padding(pad)) {
            path?.let { p ->
                item {
                    ListItem(headlineContent = { Text("Use this folder") },
                        supportingContent = { Text(p, fontFamily = FontFamily.Monospace) },
                        modifier = Modifier.testTag("folder.use").clickable { onPick(p) })
                }
                if (p != "/") item {
                    ListItem(headlineContent = { Text("..") }, modifier = Modifier.clickable { path = pathParent(p) })
                }
            }
            error?.let { e -> item { Text(e, Modifier.padding(16.dp), color = MaterialTheme.colorScheme.error) } }
            items(folders, key = { it.path }) { f ->
                ListItem(leadingContent = { Icon(Icons.Default.Folder, null) }, headlineContent = { Text(f.name) },
                    modifier = Modifier.clickable { path = f.path })
            }
        }
    }
}
