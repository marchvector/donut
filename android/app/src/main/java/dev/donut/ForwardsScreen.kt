package dev.donut

import androidx.compose.ui.platform.testTag
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import uniffi.donut_ffi.PortForward
import uniffi.donut_ffi.SshSession

/** Port forwards (ssh -L) to reach a dev server on the host. Loopback-only on the phone. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ForwardsScreen(host: Host, onBack: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var ssh by remember { mutableStateOf<SshSession?>(null) }
    val forwards = remember { mutableStateListOf<PortForward>() }
    var port by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    BackHandler(onBack = onBack)
    DisposableEffect(Unit) { onDispose { forwards.forEach { it.stop() }; scope.launch { ssh?.disconnect() } } }

    suspend fun add(p: UShort) {
        try {
            val s = ssh?.takeIf { !it.isClosed() } ?: SshSession.connect(host.target, KeystoreSigner.loadOrCreate()).also { ssh = it }
            val f = runCatching { s.forwardLocal(p, "localhost", p) }.getOrNull() ?: s.forwardLocal(0u, "localhost", p)
            forwards += f; error = null
        } catch (e: Exception) { error = describe(e) }
    }

    Scaffold(topBar = { TopAppBar(title = { Text("Port forwards") }, navigationIcon = { TextButton(onClick = onBack) { Text("Back") } }) }) { pad ->
        LazyColumn(Modifier.padding(pad).padding(horizontal = 16.dp)) {
            item {
                Row {
                    OutlinedTextField(port, { port = it.filter(Char::isDigit) }, Modifier.weight(1f).testTag("forward.port"),
                        label = { Text("Port on ${host.name}") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
                    Spacer(Modifier.width(8.dp))
                    Button(enabled = port.toIntOrNull() in 1..65535, onClick = {
                        val p = port.toInt().toUShort(); port = ""; scope.launch { add(p) }
                    }) { Text("Forward") }
                }
                Text("Listens on this phone's localhost only.", style = MaterialTheme.typography.bodySmall)
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
            items(forwards, key = { it.localPort().toInt() }) { f ->
                ListItem(
                    headlineContent = { Text("localhost:${f.localPort()}", fontFamily = FontFamily.Monospace) },
                    supportingContent = { Text("→ ${f.remote()}") },
                    trailingContent = {
                        Row {
                            TextButton(onClick = {
                                context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("http://localhost:${f.localPort()}")))
                            }) { Text("Open") }
                            TextButton(onClick = { f.stop(); forwards.remove(f) }) { Text("Stop") }
                        }
                    },
                )
            }
        }
    }
}
