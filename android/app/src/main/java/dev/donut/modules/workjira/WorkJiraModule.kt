package dev.donut.modules.workjira

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.donut.modules.ModuleContext
import dev.donut.modules.work.SendToAgentDialog
import dev.donut.modules.work.Work
import dev.donut.modules.work.WorkChip
import dev.donut.modules.work.WorkColor
import dev.donut.modules.work.WorkProblemView
import dev.donut.modules.work.WorkSendItem
import dev.donut.modules.work.WorkUnavailable
import dev.donut.modules.work.workRow
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.donut_ffi.JiraIssue
import uniffi.donut_ffi.JiraPriority
import uniffi.donut_ffi.JiraTone
import uniffi.donut_ffi.JiraView
import uniffi.donut_ffi.workList

/**
 * Jira (#77), from herdr-app's github mod (jira-panel.js), the twin of
 * ios/.../WorkJiraModule.swift: your open issues (Mine), the open sprint (Sprint, limited to the
 * `projects` setting's keys) or everything open (All), grouped by status in working order; search
 * by key, text or JQL; tap to open, ➤ to send to an agent. Read-only, through the host's `twg`.
 */
@Composable
fun WorkJiraModule(ctx: ModuleContext) {
    if (ctx.status.available) JiraPanel(ctx)
    else WorkUnavailable(ctx, "Your Jira issues and the sprint, through the host's twg login.")
}

@Composable
private fun JiraPanel(ctx: ModuleContext) {
    val model = remember(ctx.host.id) { JiraModel.of(ctx.host.id, ctx.setting("scope")) }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val projectsSetting = ctx.setting("projects")
    val projects = remember(projectsSetting) { workList(projectsSetting) }
    var field by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf<WorkSendItem?>(null) }
    var folded by remember { mutableStateOf(setOf<String>()) }
    fun reload() = scope.launch { model.load(ctx.modules.session, projects) }

    LaunchedEffect(model.view, model.query, projectsSetting, ctx.hub.phase) { model.load(ctx.modules.session, projects) }
    LaunchedEffect(Unit) { while (true) { delay(15_000); if (model.due) model.load(ctx.modules.session, projects) } }

    Column(Modifier.fillMaxSize()) {
        Column(Modifier.padding(horizontal = 12.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().testTag("jira.view")) {
                listOf(JiraView.MINE to "Mine", JiraView.SPRINT to "Sprint", JiraView.ALL to "All").forEachIndexed { i, (v, label) ->
                    SegmentedButton(selected = model.view == v, onClick = { model.view = v }, shape = SegmentedButtonDefaults.itemShape(i, 3),
                        modifier = Modifier.testTag("jira.view.${label.lowercase()}")) { Text(label) }
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(field, { field = it }, Modifier.weight(1f).testTag("jira.search"), singleLine = true,
                    placeholder = { Text("ABC-123, text, or JQL…") },
                    leadingIcon = { Icon(Icons.Default.Search, null) },
                    trailingIcon = if (field.isNotEmpty() || model.query.isNotEmpty()) ({
                        IconButton(onClick = { field = ""; model.query = "" }) { Icon(Icons.Default.Clear, "Clear search") }
                    }) else null,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { model.query = field.trim() }))
                if (model.loading) CircularProgressIndicator(Modifier.padding(8.dp).size(20.dp), strokeWidth = 2.dp)
                else IconButton(onClick = { reload() }, Modifier.testTag("jira.refresh")) { Icon(Icons.Default.Refresh, "Refresh") }
            }
            model.warning?.let { Text(it, color = WorkColor.orange, style = MaterialTheme.typography.bodySmall, maxLines = 2) }
        }
        HorizontalDivider()
        val p = model.problem
        when {
            p != null -> Column(Modifier.verticalScroll(rememberScrollState())) { WorkProblemView(p, "twg") { reload() } }
            model.groups.isEmpty() -> Text(if (model.loading || model.loadedAt == null) "Loading…" else "No issues.",
                color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(16.dp).testTag("jira.empty"))
            else -> LazyColumn(Modifier.fillMaxSize().testTag("jira.list")) {
                model.groups.forEach { g ->
                    val shut = g.name in folded
                    item(key = "group:${g.name}") {
                        Row(Modifier.fillMaxWidth().clickable { folded = if (shut) folded - g.name else folded + g.name }
                            .padding(horizontal = 12.dp, vertical = 8.dp).testTag("jira.group.${g.name}"),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(if (shut) "▸" else "▾", fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Box(Modifier.size(8.dp).background(JiraLook.color(g.tone), CircleShape))
                            Text(g.name.uppercase(), fontSize = 11.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                            Text("${g.issues.size}", fontSize = 11.sp, fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        HorizontalDivider()
                    }
                    if (!shut) items(g.issues, key = { it.key }) { i ->
                        JiraRow(i, showAssignee = model.view != JiraView.MINE, onOpen = { Work.open(context, i.url) },
                            onSend = { sending = WorkSendItem(i.key, i.summary, i.line) })
                    }
                }
                if (model.more) item {
                    Text("Showing the first ${model.count}. Search to narrow it down.", style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(12.dp))
                }
            }
        }
    }
    sending?.let { item -> SendToAgentDialog(item, ctx.host.id, ctx.hub) { sending = null } }
}

object JiraLook {
    fun color(t: JiraTone): Color = when (t) {
        JiraTone.BLOCKED -> WorkColor.red
        JiraTone.REVIEW -> WorkColor.purple
        JiraTone.DONE -> WorkColor.green
        JiraTone.PROGRESS -> WorkColor.blue
        JiraTone.TODO -> WorkColor.grey
    }

    fun color(p: JiraPriority): Color = when (p) {
        JiraPriority.HIGHEST -> WorkColor.red
        JiraPriority.HIGH -> WorkColor.orange
        JiraPriority.MEDIUM -> WorkColor.yellow
        JiraPriority.LOW -> WorkColor.blue
        JiraPriority.OTHER -> WorkColor.grey
    }
}

/** An issue row: the status bar, type · key · age · priority, the summary, then who and the parent. */
@Composable
fun JiraRow(issue: JiraIssue, showAssignee: Boolean, onOpen: () -> Unit, onSend: () -> Unit) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Row(Modifier.workRow(onOpen).testTag("jira.issue.${issue.key}"), verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.width(3.dp).height(40.dp).background(JiraLook.color(issue.tone), RoundedCornerShape(2.dp)))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (issue.issueType.isNotEmpty()) Text(issue.issueType, color = dim, fontSize = 11.sp)
                Text(issue.key, color = MaterialTheme.colorScheme.primary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.weight(1f))
                Text(Work.age(issue.updatedMs), color = dim, fontSize = 10.sp)
                if (issue.priority.isNotEmpty()) WorkChip(issue.priority, JiraLook.color(issue.priorityLevel))
            }
            Text(issue.summary, style = MaterialTheme.typography.bodyMedium)
            if (showAssignee || issue.parentKey != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (showAssignee) Text(issue.assignee ?: "Unassigned", color = dim, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    issue.parentKey?.let { Text("↑ $it ${issue.parentSummary ?: ""}", color = dim, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                }
            }
        }
        IconButton(onClick = onSend, Modifier.testTag("jira.send.${issue.key}")) { Icon(Icons.AutoMirrored.Filled.Send, "Send to agent", tint = dim) }
    }
}
