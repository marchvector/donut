package dev.donut.modules.work

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.donut.HubController
import dev.donut.describe
import dev.donut.modules.ModuleAvailability
import dev.donut.modules.ModuleContext
import kotlinx.coroutines.launch
import uniffi.donut_ffi.WorkProblem
import uniffi.donut_ffi.workAge

/*
 * What the Work modules (GitHub #76, Jira #77) share, the twin of
 * ios/Donut/Modules/Work/WorkViews.swift: Send to agent, the problem a host CLI reported (with how
 * to fix it), the greyed view when the host lacks the tool, and a row's age. The data comes from
 * the core (`SshSession.githubSearch`, `jiraIssues`), already cleaned.
 */

/** A PR, issue or ticket on its way to an agent: [line] first (built in the core), then the prompt. */
data class WorkSendItem(val key: String, val summary: String, val line: String)

object Work {
    fun age(ms: ULong?): String = ms?.let { workAge(it, System.currentTimeMillis().toULong()) } ?: ""

    /** Open a link from a host CLI: the core lets only https through; check again here. */
    fun open(context: Context, url: String?) {
        if (url == null || !url.startsWith("https://")) return
        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
    }
}

object WorkColor {
    val green = Color(0xFF4BCE97)
    val red = Color(0xFFF87168)
    val purple = Color(0xFF9F8FEF)
    val grey = Color(0xFF8993A4)
    val yellow = Color(0xFFF5CD47)
    val blue = Color(0xFF579DFF)
    val orange = Color(0xFFFF8B00)
}

@Composable
fun WorkChip(text: String, color: Color) {
    Text(text, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, color = color,
        modifier = Modifier.background(color.copy(alpha = 0.15f), RoundedCornerShape(4.dp)).padding(horizontal = 5.dp, vertical = 1.dp))
}

/** When the module is off or the host lacks the tool: its name, the hint and Set up. */
@Composable
fun WorkUnavailable(ctx: ModuleContext, detail: String) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Column(Modifier.fillMaxWidth().padding(16.dp).testTag("work.unavailable.${ctx.id}"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(ctx.status.title, style = MaterialTheme.typography.titleMedium, color = dim)
        Text(detail, style = MaterialTheme.typography.bodyMedium, color = dim)
        ModuleAvailability(ctx)
    }
}

/** What a host CLI said is wrong, and how to put it right on the host (in a terminal). */
@Composable
fun WorkProblemView(problem: WorkProblem, tool: String, retry: () -> Unit) {
    val (title, detail, command) = when (problem) {
        is WorkProblem.Missing -> Triple("$tool isn't installed on this host",
            if (tool == "gh") "Install the GitHub CLI on the host." else "Install Atlassian's twg CLI on the host so it's on the login shell's PATH (or in ~/.local/bin).",
            if (tool == "gh") "brew install gh" else "twg setup")
        is WorkProblem.LoggedOut -> Triple("$tool isn't signed in", "Sign in on the host, in a terminal. donut never sees or stores the token.",
            if (tool == "gh") "gh auth login" else "twg login")
        is WorkProblem.KeychainLocked -> Triple("The keychain is locked",
            "$tool's login is in the host's login keychain, which is locked for SSH sessions until it's unlocked.", "security unlock-keychain")
        is WorkProblem.Upgrade -> Triple("$tool needs an update", "$tool is below the version it needs.", "$tool upgrade")
        is WorkProblem.NoRepos -> Triple("No watched repos yet", "Choose the repos Watched lists in Settings → Modules → GitHub.", null)
        is WorkProblem.Failed -> Triple("Couldn't load", problem.detail, null)
    }
    Column(Modifier.fillMaxWidth().padding(16.dp).testTag("work.problem"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.testTag("work.problem.title"))
        Text(detail, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (command != null) {
            Text(command, fontFamily = FontFamily.Monospace, fontSize = 12.sp,
                modifier = Modifier.background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(6.dp)).padding(8.dp))
        }
        TextButton(onClick = retry, modifier = Modifier.testTag("work.retry")) { Text("Try again") }
    }
}

/**
 * Send to agent: pick a running agent, add a prompt; the item's line and the prompt are typed
 * into its terminal (hc `terminal.send`, Enter pressed). The last agent used is kept per host.
 */
@Composable
fun SendToAgentDialog(item: WorkSendItem, hostId: String, hub: HubController, onDone: () -> Unit) {
    val context = LocalContext.current
    val prefs = remember { context.getSharedPreferences("donut.work", Context.MODE_PRIVATE) }
    val key = "send.agent.$hostId"
    val agents = hub.agents
    var agent by remember {
        val last = prefs.getString(key, null)
        mutableStateOf((agents.firstOrNull { it.address == last } ?: agents.firstOrNull { it.state == "idle" } ?: agents.firstOrNull())?.address ?: "")
    }
    var prompt by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Send to agent") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(item.key, style = MaterialTheme.typography.titleSmall)
                Text(item.summary, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (agents.isEmpty()) Text("No agents running on this host.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                agents.forEach { a ->
                    Row(Modifier.fillMaxWidth().selectable(selected = agent == a.address, role = Role.RadioButton, onClick = { agent = a.address; failure = null })
                        .testTag("work.send.agent.${a.address}"), verticalAlignment = Alignment.CenterVertically) {
                        RadioButton(selected = agent == a.address, onClick = null)
                        Text("${a.name} · ${a.state}", Modifier.padding(start = 8.dp))
                    }
                }
                OutlinedTextField(prompt, { prompt = it }, label = { Text("Prompt (optional)") },
                    placeholder = { Text("What should the agent do with it?") },
                    modifier = Modifier.fillMaxWidth().heightIn(min = 96.dp).testTag("work.send.prompt"))
                Text("The agent gets the item's key, title, state and link, then your prompt.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                failure?.let { Text(it, color = MaterialTheme.colorScheme.error, modifier = Modifier.testTag("work.send.error")) }
            }
        },
        confirmButton = {
            TextButton(enabled = !sending && agent.isNotEmpty(), modifier = Modifier.testTag("work.send.go"), onClick = {
                if (hub.agents.none { it.address == agent }) { failure = "That agent isn't running. Pick another."; return@TextButton }
                val extra = prompt.trim()
                sending = true
                scope.launch {
                    try {
                        hub.sendReply(agent, item.line + if (extra.isEmpty()) "" else "\n\n$extra", false)
                        prefs.edit().putString(key, agent).apply()
                        onDone()
                    } catch (e: kotlinx.coroutines.CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        failure = "Send failed: ${describe(e)}"
                    } finally {
                        sending = false
                    }
                }
            }) { Text(if (sending) "Sending…" else "Send") }
        },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancel") } },
    )
}

/** A clickable row that doesn't swallow its trailing button's taps. */
fun Modifier.workRow(onClick: () -> Unit): Modifier = this.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 12.dp, vertical = 6.dp)
