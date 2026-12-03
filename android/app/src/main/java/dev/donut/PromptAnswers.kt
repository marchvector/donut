package dev.donut

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import uniffi.donut_ffi.AgentRow
import uniffi.donut_ffi.BlockedPrompt
import uniffi.donut_ffi.PromptChoice

/**
 * One-tap answers for a blocked agent (issue #8; mirrors iOS PromptAnswers.swift): the prompt on
 * its screen, parsed in Rust, as buttons. Options that grant a lasting permission ask a second
 * time. When the parse is unsure there are no buttons, only "Open terminal".
 */
@Composable
fun PromptAnswers(hub: HubController, agent: AgentRow, onOpenTerminal: () -> Unit, compact: Boolean = false) {
    val scope = rememberCoroutineScope()
    var prompt by remember(agent.address) { mutableStateOf<BlockedPrompt?>(null) }
    var loaded by remember(agent.address) { mutableStateOf(false) }
    var sending by remember(agent.address) { mutableStateOf(false) }
    var sent by remember(agent.address) { mutableStateOf(false) }
    var note by remember(agent.address) { mutableStateOf<String?>(null) }
    var confirming by remember(agent.address) { mutableStateOf<PromptChoice?>(null) }

    suspend fun load() {
        sent = false
        prompt = if (agent.blocked) hub.readPrompt(agent.address) else null
        loaded = true
    }

    fun send(o: PromptChoice, p: BlockedPrompt, confirmed: Boolean) {
        confirming = null
        scope.launch {
            sending = true
            try {
                hub.answerPrompt(agent.address, p.fingerprint, o.n, confirmed)
                note = "Sent \"${o.label}\""
                prompt = null
                sent = true
            } catch (e: Exception) {
                note = e.message ?: e.toString()
                load()
            } finally {
                sending = false
            }
        }
    }

    LaunchedEffect(agent.address, agent.turn, agent.blocked, agent.statusMs) { load() }

    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        val p = prompt
        if (p != null) {
            if (!compact) p.title?.let { Text(it, style = MaterialTheme.typography.labelMedium, color = Color.Gray) }
            Text(p.question, style = if (compact) MaterialTheme.typography.bodySmall else MaterialTheme.typography.bodyMedium,
                maxLines = if (compact) 2 else Int.MAX_VALUE)
            if (!compact && p.body.isNotEmpty()) {
                Text(p.body.joinToString("\n"), Modifier.fillMaxWidth()
                    .background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(6.dp)).padding(6.dp),
                    fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, maxLines = 8)
            }
            p.options.filter { it.answerable }.forEach { o ->
                val tint = if (o.lasting) Color(0xFFFFA500) else Accent
                Row(
                    Modifier.fillMaxWidth()
                        .background(tint.copy(alpha = 0.15f), RoundedCornerShape(8.dp))
                        .clickable(enabled = !sending) { if (o.lasting) confirming = o else send(o, p, false) }
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("${o.n}", fontFamily = FontFamily.Monospace, color = Color.Gray, style = MaterialTheme.typography.labelSmall)
                    Spacer(Modifier.width(6.dp))
                    Column(Modifier.weight(1f)) {
                        Text(o.label, maxLines = if (compact) 1 else 3)
                        if (!compact) o.detail?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = Color.Gray) }
                    }
                    if (o.lasting) Text("⚠", color = tint)
                }
            }
            if (p.options.any { !it.answerable }) TextButton(onClick = onOpenTerminal) { Text("Type an answer in the terminal") }
        } else if (loaded && !sent) {
            TextButton(onClick = onOpenTerminal) { Text("Open terminal to answer") }
        } else if (!loaded) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        note?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = Color.Gray) }
    }

    confirming?.let { o ->
        AlertDialog(
            onDismissRequest = { confirming = null },
            title = { Text("Grant a lasting permission?") },
            text = { Text("\"${o.label}\" keeps applying after this prompt.") },
            confirmButton = { TextButton(onClick = { prompt?.let { send(o, it, true) } }) { Text("Yes, ${o.label}") } },
            dismissButton = { TextButton(onClick = { confirming = null }) { Text("Cancel") } },
        )
    }
}
