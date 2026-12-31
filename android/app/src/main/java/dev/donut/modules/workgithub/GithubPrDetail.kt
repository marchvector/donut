package dev.donut.modules.workgithub

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.donut.describe
import dev.donut.modules.work.Work
import dev.donut.modules.work.WorkChip
import dev.donut.modules.work.WorkColor
import dev.donut.modules.work.WorkProblemView
import dev.donut.modules.work.WorkSendItem
import uniffi.donut_ffi.GhCheckState
import uniffi.donut_ffi.GhPrDetail
import uniffi.donut_ffi.GhRef
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.WorkProblem

/**
 * One PR's details (#76), full screen: state, branch and size, reviews, requested reviewers,
 * labels, the description (plain text, cleaned in the core), checks, Open in browser and Send to
 * agent. The twin of ios/.../GithubPrDetail.swift.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun GithubPrDetailDialog(ref: GhRef, session: SshSession?, onSend: (WorkSendItem) -> Unit, onDismiss: () -> Unit) {
    val context = LocalContext.current
    var detail by remember { mutableStateOf<GhPrDetail?>(null) }
    var problem by remember { mutableStateOf<WorkProblem?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(ref, attempt) {
        if (session == null) { problem = WorkProblem.Failed("Not connected to the host."); return@LaunchedEffect }
        try {
            val r = session.githubPr(ref.repo, ref.number)
            detail = r.detail; problem = r.problem
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            problem = WorkProblem.Failed(describe(e))
        }
    }
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize().testTag("github.detail")) {
            Column(Modifier.fillMaxSize()) {
                Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("${ref.repo.substringAfter('/')}#${ref.number}", style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f).padding(start = 8.dp))
                    TextButton(onClick = onDismiss, Modifier.testTag("github.detail.done")) { Text("Done") }
                }
                HorizontalDivider()
                val d = detail
                val p = problem
                when {
                    d != null -> Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        val pr = d.pr
                        Text(pr.title, style = MaterialTheme.typography.titleLarge, modifier = Modifier.testTag("github.detail.title"))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                            WorkChip(pr.stateLabel, GithubLook.color(pr))
                            GithubLook.checks(pr.checks)?.let { (g, c, label) -> Text("$g $label", color = c, fontSize = 12.sp) }
                        }
                        Field("Author", pr.author)
                        Field("Branch", "${pr.branch} → ${pr.base}", mono = true)
                        Field("Changes", "${d.changedFiles} files · +${pr.additions} −${pr.deletions}")
                        d.createdMs?.let { Field("Opened", "${Work.age(it)} ago") }
                        if (d.comments > 0u) Field("Comments", "${d.comments}")
                        if (d.reviews.isNotEmpty() || d.requested.isNotEmpty()) {
                            Heading("Reviews")
                            d.reviews.forEach { r ->
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text(r.author, Modifier.weight(1f))
                                    WorkChip(r.state.replace('_', ' ').lowercase().replaceFirstChar { it.uppercase() }, reviewColor(r.state))
                                }
                            }
                            if (d.requested.isNotEmpty()) Field("Requested", d.requested.joinToString(", "), tag = "github.detail.requested")
                        }
                        if (d.labels.isNotEmpty()) {
                            Heading("Labels")
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) { d.labels.forEach { WorkChip(it.name, GithubLook.label(it.color)) } }
                        }
                        Heading("Description")
                        Text(d.body.ifEmpty { "No description." }, style = MaterialTheme.typography.bodyMedium,
                            color = if (d.body.isEmpty()) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface)
                        Heading("Checks · ${d.checks.size}")
                        if (d.checks.isEmpty()) Text("No checks reported.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                        d.checks.forEach { c ->
                            Row(Modifier.fillMaxWidth().clickable(enabled = c.url != null) { Work.open(context, c.url) }.padding(vertical = 4.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                val (g, col) = checkLook(c.state)
                                Text(g, color = col)
                                Text(c.name)
                            }
                        }
                        Spacer(Modifier.padding(4.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(onClick = { onSend(WorkSendItem("${pr.repo}#${pr.number}", pr.title, pr.line)) }, Modifier.testTag("github.detail.send")) {
                                Text("Send to agent")
                            }
                            if (pr.url != null) OutlinedButton(onClick = { Work.open(context, pr.url) }) { Text("Open in browser") }
                        }
                    }
                    p != null -> Column(Modifier.verticalScroll(rememberScrollState())) { WorkProblemView(p, "gh") { attempt++ } }
                    else -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                }
            }
        }
    }
}

@Composable
private fun Heading(text: String) {
    Text(text.uppercase(), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 6.dp))
}

@Composable
private fun Field(label: String, value: String, mono: Boolean = false, tag: String? = null) {
    Row(Modifier.fillMaxWidth().let { if (tag != null) it.testTag(tag) else it }) {
        Text(label, Modifier.padding(end = 12.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, fontFamily = if (mono) FontFamily.Monospace else null)
    }
}

private fun reviewColor(s: String): Color = when (s) {
    "APPROVED" -> WorkColor.green
    "CHANGES_REQUESTED" -> WorkColor.red
    else -> WorkColor.grey
}

private fun checkLook(s: GhCheckState): Pair<String, Color> = when (s) {
    GhCheckState.SUCCESS -> "✓" to WorkColor.green
    GhCheckState.FAILURE -> "✗" to WorkColor.red
    GhCheckState.PENDING -> "●" to WorkColor.yellow
    GhCheckState.NEUTRAL -> "–" to WorkColor.grey
}
