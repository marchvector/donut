package dev.donut

import androidx.compose.ui.platform.testTag
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.speech.RecognizerIntent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import uniffi.donut_ffi.TermKey

/** Saved prompts and commands, one tap to insert. */
class SnippetStore(context: Context) {
    private val prefs = context.getSharedPreferences("donut", Context.MODE_PRIVATE)
    var items by mutableStateOf(
        prefs.getString("snippets.v1", null)?.split('\u0000')?.filter { it.isNotEmpty() }
            ?: listOf("/compact", "/clear", "Continue.", "Run the tests and fix what fails.", "git status"))
        private set

    fun add(s: String) {
        val t = s.trim(); if (t.isEmpty() || t in items) return
        items = listOf(t) + items; save()
    }
    fun remove(s: String) { items = items - s; save() }
    private fun save() = prefs.edit().putString("snippets.v1", items.joinToString("\u0000")).apply()
}

/** Write or dictate a prompt with the normal keyboard (autocorrect on), then send it. */
@OptIn(ExperimentalMaterial3Api::class, androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun ComposeSheet(controller: TerminalController, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val snippets = remember { SnippetStore(context) }
    var text by remember { mutableStateOf("") }
    val speech = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        if (r.resultCode == Activity.RESULT_OK) {
            r.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.let { said ->
                text += (if (text.isEmpty() || text.endsWith(' ') || text.endsWith('\n')) "" else " ") + said
            }
        }
    }
    fun deliver(enter: Boolean) {
        if (enter) {
            controller.paste(text)
            controller.key(TermKey.Enter, uniffi.donut_ffi.KeyMods(false, false, false))
        } else {
            controller.insert(text) // never runs lines, even without bracketed paste
        }
        onDismiss()
    }

    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp).imePadding()) {
            OutlinedTextField(text, { text = it }, Modifier.fillMaxWidth().heightIn(min = 140.dp).testTag("compose.text"),
                placeholder = { Text("Message for the terminal…") })
            Row(Modifier.horizontalScroll(rememberScrollState()).padding(vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                AssistChip(onClick = { snippets.add(text) }, label = { Text("Save") }, enabled = text.isNotBlank())
                snippets.items.forEach { s ->
                    AssistChip(onClick = { text += s }, label = { Text(s, maxLines = 1) })
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                FilledTonalIconButton(onClick = {
                    speech.launch(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                        .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
                        .putExtra(RecognizerIntent.EXTRA_PROMPT, "Dictate for the terminal"))
                }) { Icon(Icons.Default.Mic, "Dictate") }
                Spacer(Modifier.weight(1f))
                TextButton(enabled = text.isNotEmpty(), onClick = { deliver(false) }, modifier = Modifier.testTag("compose.insert")) { Text("Insert") }
                Button(enabled = text.isNotEmpty(), onClick = { deliver(true) }, modifier = Modifier.testTag("compose.send")) { Text("Send") }
            }
        }
    }
}
