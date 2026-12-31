package dev.donut.modules.workgithub

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.ui.text.font.FontFamily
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
import uniffi.donut_ffi.GhChecks
import uniffi.donut_ffi.GhIssue
import uniffi.donut_ffi.GhIssueState
import uniffi.donut_ffi.GhKind
import uniffi.donut_ffi.GhPr
import uniffi.donut_ffi.GhPrState
import uniffi.donut_ffi.GhRef
import uniffi.donut_ffi.GhReview
import uniffi.donut_ffi.GhView
import uniffi.donut_ffi.githubRef
import uniffi.donut_ffi.workList

/**
 * GitHub (#76), from herdr-app's github mod, the twin of ios/.../WorkGithubModule.swift: open
 * pull requests and issues that involve you (Mine) or sit in the watched repos (Watched), a search
 * (text, a repo, or `repo#12` to open a PR), PR rows with state, checks, review, branch, +/- and
 * age, a PR's details, and Send to agent. Everything comes from the host's own `gh` login over
 * SSH; the token never leaves the host. Settings: `show` and `watch`.
 */
@Composable
fun WorkGithubModule(ctx: ModuleContext) {
    if (ctx.status.available) GithubPanel(ctx)
    else WorkUnavailable(ctx, "Pull requests and issues, through the host's gh login.")
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun GithubPanel(ctx: ModuleContext) {
    val model = remember(ctx.host.id) { GithubModel.of(ctx.host.id) }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val watchSetting = ctx.setting("watch")
    val watched = remember(watchSetting) { workList(watchSetting) }
    val show = ctx.setting("show")
    var field by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf<WorkSendItem?>(null) }
    var opened by remember { mutableStateOf<GhRef?>(null) }
    fun reload() = scope.launch { model.load(ctx.modules.session, watched) }

    LaunchedEffect(model.view, model.kind, model.query, watchSetting, ctx.hub.phase, show) {
        if (show == "prs") model.kind = GhKind.PR else if (show == "issues") model.kind = GhKind.ISSUE
        model.load(ctx.modules.session, watched)
    }
    LaunchedEffect(Unit) {
        // The mod's poll: every 15 s, reload a list older than three minutes.
        while (true) { delay(15_000); if (model.due) model.load(ctx.modules.session, watched) }
    }

    Column(Modifier.fillMaxSize()) {
        Column(Modifier.padding(horizontal = 12.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                SingleChoiceSegmentedButtonRow(Modifier.weight(1f).testTag("github.view")) {
                    listOf(GhView.MINE to "Mine", GhView.WATCHED to "Watched").forEachIndexed { i, (v, label) ->
                        SegmentedButton(selected = model.view == v, onClick = { model.view = v }, shape = SegmentedButtonDefaults.itemShape(i, 2),
                            modifier = Modifier.testTag("github.view.${label.lowercase()}")) { Text(label) }
                    }
                }
                if (show == "both") {
                    SingleChoiceSegmentedButtonRow(Modifier.weight(1f).testTag("github.kind")) {
                        listOf(GhKind.PR to "PRs", GhKind.ISSUE to "Issues").forEachIndexed { i, (k, label) ->
                            SegmentedButton(selected = model.kind == k, onClick = { model.kind = k }, shape = SegmentedButtonDefaults.itemShape(i, 2),
                                modifier = Modifier.testTag("github.kind.${label.lowercase()}")) { Text(label) }
                        }
                    }
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(field, { field = it }, Modifier.weight(1f).testTag("github.search"), singleLine = true,
                    placeholder = { Text("repo, repo#123, or text…") },
                    leadingIcon = { Icon(Icons.Default.Search, null) },
                    trailingIcon = if (field.isNotEmpty() || model.query.isNotEmpty()) ({
                        IconButton(onClick = { field = ""; model.query = "" }) { Icon(Icons.Default.Clear, "Clear search") }
                    }) else null,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = {
                        val q = field.trim()
                        val ref = githubRef(q, watched)
                        when {
                            ref != null && model.kind == GhKind.ISSUE -> Work.open(context, "https://github.com/${ref.repo}/issues/${ref.number}")
                            ref != null -> opened = ref
                            else -> model.query = q
                        }
                    }))
                if (model.loading) CircularProgressIndicator(Modifier.padding(8.dp).size(20.dp), strokeWidth = 2.dp)
                else IconButton(onClick = { reload() }, Modifier.testTag("github.refresh")) { Icon(Icons.Default.Refresh, "Refresh") }
            }
            model.warning?.let { Text(it, color = WorkColor.orange, style = MaterialTheme.typography.bodySmall, maxLines = 2) }
        }
        HorizontalDivider()
        val p = model.problem
        val items = if (model.kind == GhKind.PR) model.prs.size else model.issues.size
        when {
            p != null -> Column(Modifier.verticalScroll(rememberScrollState())) { WorkProblemView(p, "gh") { reload() } }
            items == 0 -> Text(if (model.loading || model.loadedAt == null) "Loading…" else if (model.kind == GhKind.PR) "No open pull requests." else "No open issues.",
                color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(16.dp).testTag("github.empty"))
            else -> LazyColumn(Modifier.fillMaxSize().testTag("github.list")) {
                if (model.kind == GhKind.PR) {
                    items(model.prs, key = { "${it.repo}#${it.number}" }) { pr ->
                        GithubPrRow(pr, onOpen = { opened = GhRef(pr.repo, pr.number) },
                            onSend = { sending = WorkSendItem("${pr.repo}#${pr.number}", pr.title, pr.line) })
                        HorizontalDivider()
                    }
                } else {
                    items(model.issues, key = { "${it.repo}#${it.number}" }) { i ->
                        GithubIssueRow(i, onOpen = { Work.open(context, i.url) },
                            onSend = { sending = WorkSendItem("${i.repo}#${i.number}", i.title, i.line) })
                        HorizontalDivider()
                    }
                }
                if (model.total > items.toUInt()) {
                    item { Text("Showing $items of ${model.total}. Search to narrow it down.", style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(12.dp)) }
                }
            }
        }
    }
    sending?.let { item -> SendToAgentDialog(item, ctx.host.id, ctx.hub) { sending = null } }
    opened?.let { ref ->
        GithubPrDetailDialog(ref, ctx.modules.session, onSend = { opened = null; sending = it }, onDismiss = { opened = null })
    }
}

object GithubLook {
    fun color(pr: GhPr): Color = when (pr.state) {
        GhPrState.MERGED -> WorkColor.purple
        GhPrState.CLOSED -> WorkColor.red
        GhPrState.DRAFT -> WorkColor.grey
        GhPrState.OPEN -> when (pr.review) {
            GhReview.APPROVED -> WorkColor.green
            GhReview.CHANGES_REQUESTED -> WorkColor.red
            else -> WorkColor.blue
        }
    }

    /** (glyph, colour, label) for a PR's checks. */
    fun checks(c: GhChecks?): Triple<String, Color, String>? = when (c) {
        GhChecks.PASSING -> Triple("✓", WorkColor.green, "checks passing")
        GhChecks.FAILING -> Triple("✗", WorkColor.red, "checks failing")
        GhChecks.PENDING -> Triple("●", WorkColor.yellow, "checks pending")
        null -> null
    }

    fun color(i: GhIssue): Color = when (i.state) {
        GhIssueState.OPEN -> WorkColor.green
        GhIssueState.CLOSED -> WorkColor.purple
        GhIssueState.NOT_PLANNED -> WorkColor.grey
    }

    fun label(hex: String?): Color = hex?.takeIf { it.length == 6 }?.toLongOrNull(16)?.let { Color(0xFF000000 or it) } ?: WorkColor.grey
}

@Composable
private fun StateBar(color: Color) {
    Box(Modifier.width(3.dp).height(44.dp).background(color, RoundedCornerShape(2.dp)))
}

/** A PR row: the state bar, repo · #number · age · checks, the title, and author · branch · +/-. */
@Composable
fun GithubPrRow(pr: GhPr, onOpen: () -> Unit, onSend: () -> Unit) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Row(Modifier.workRow(onOpen).testTag("github.pr.${pr.repo}#${pr.number}"), verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        StateBar(GithubLook.color(pr))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(pr.repo.substringAfter('/'), color = dim, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text("#${pr.number}", color = MaterialTheme.colorScheme.primary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.weight(1f))
                Text(Work.age(pr.updatedMs), color = dim, fontSize = 10.sp)
                GithubLook.checks(pr.checks)?.let { (g, c, _) -> Text(g, color = c, fontSize = 11.sp) }
                WorkChip(pr.stateLabel, GithubLook.color(pr))
            }
            Text(pr.title, style = MaterialTheme.typography.bodyMedium)
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(pr.author, color = dim, fontSize = 11.sp)
                if (pr.branch.isNotEmpty()) Text(pr.branch, color = dim, fontSize = 11.sp, fontFamily = FontFamily.Monospace, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                Text("+${pr.additions}", color = WorkColor.green, fontSize = 11.sp)
                Text("−${pr.deletions}", color = WorkColor.red, fontSize = 11.sp)
            }
        }
        IconButton(onClick = onSend, Modifier.testTag("github.send.${pr.repo}#${pr.number}")) {
            Icon(Icons.AutoMirrored.Filled.Send, "Send to agent", tint = dim)
        }
    }
}

/** An issue row: the state bar, repo · #number · age · comments, the title, author → assignees and labels. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun GithubIssueRow(issue: GhIssue, onOpen: () -> Unit, onSend: () -> Unit) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Row(Modifier.workRow(onOpen).testTag("github.issue.${issue.repo}#${issue.number}"), verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        StateBar(GithubLook.color(issue))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(issue.repo.substringAfter('/'), color = dim, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text("#${issue.number}", color = MaterialTheme.colorScheme.primary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.weight(1f))
                Text(Work.age(issue.updatedMs), color = dim, fontSize = 10.sp)
                if (issue.comments > 0u) Text("💬 ${issue.comments}", color = dim, fontSize = 10.sp)
                if (issue.state != GhIssueState.OPEN) WorkChip(issue.stateLabel, GithubLook.color(issue))
            }
            Text(issue.title, style = MaterialTheme.typography.bodyMedium)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(issue.author, color = dim, fontSize = 11.sp)
                if (issue.assignees.isNotEmpty()) Text("→ ${issue.assignees.joinToString(", ")}", color = dim, fontSize = 11.sp)
                issue.labels.forEach { WorkChip(it.name, GithubLook.label(it.color)) }
            }
        }
        IconButton(onClick = onSend, Modifier.testTag("github.send.${issue.repo}#${issue.number}")) {
            Icon(Icons.AutoMirrored.Filled.Send, "Send to agent", tint = dim)
        }
    }
}

