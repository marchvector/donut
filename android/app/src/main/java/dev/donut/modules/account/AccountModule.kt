package dev.donut.modules.account

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.donut.modules.ModuleAvailability
import dev.donut.modules.ModuleContext
import dev.donut.modules.Placement
import dev.donut.modules.Warn
import uniffi.donut_ffi.AccountCard
import uniffi.donut_ffi.ClaudeAccount
import uniffi.donut_ffi.ClaudeAccounts
import uniffi.donut_ffi.ClaudeUsage
import uniffi.donut_ffi.UsageLevel
import uniffi.donut_ffi.UsagePace

private val Green = Color(0xFF4BCE97)
private val Yellow = Color(0xFFF5CD47)
private val Orange = Color(0xFFFF8B00)
private val Red = Color(0xFFF87168)

private fun levelColor(l: UsageLevel) = when (l) {
    UsageLevel.LOW -> Green
    UsageLevel.MEDIUM -> Yellow
    UsageLevel.HIGH -> Orange
    UsageLevel.CRITICAL -> Red
}

/**
 * Account (#74), the twin of ios/Donut/Modules/Account/AccountModule.swift: main-plus's Claude
 * account card from the host's cswap. It shows the focused session's account
 * (`account_card = session`) or the host's default login (`local`), with its 5-hour and 7-day
 * limits. Tapping it (in a column) opens every account with every limit, resets and pace, the
 * sessions on it, and Make default (`cswap switch`, after a confirm). On a phone the card and the
 * accounts fill the page. Polled every minute while on screen.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AccountModule(ctx: ModuleContext) {
    if (!ctx.status.available) {
        Column(Modifier.fillMaxWidth().padding(16.dp).testTag("account.unavailable"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("CLAUDE ACCOUNT", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            ModuleAvailability(ctx)
        }
        return
    }
    val c = remember(ctx.host.id) { AccountController.of(ctx.host.id) }
    DisposableEffect(c) {
        c.appeared { ctx.modules.session }
        onDispose { c.disappeared() }
    }
    var showingAll by remember { mutableStateOf(false) }
    val agentName: (String) -> String = { a -> ctx.hub.agents.firstOrNull { it.address == a }?.name ?: a }
    val card = c.card(ctx.setting("account_card"))
    Column(Modifier.fillMaxWidth().padding(if (ctx.placement == Placement.Phone) 16.dp else 0.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        AccountCardView(card, c.loading, c.problem, agentName,
            onRefresh = { c.refresh(ctx.modules.session) },
            modifier = Modifier.testTag("account.card").clickable(enabled = ctx.placement == Placement.Column) { showingAll = true })
        val accounts = c.accounts
        if (ctx.placement == Placement.Phone && accounts != null) {
            AccountsList(accounts, c, ctx.host.name, onSwitch = { c.switchTo(it, ctx.modules.session) }, agentName = agentName)
        }
    }
    if (showingAll) {
        ModalBottomSheet(onDismissRequest = { showingAll = false }, modifier = Modifier.testTag("account.sheet")) {
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp)) {
                Text("Claude accounts", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(bottom = 12.dp))
                val accounts = c.accounts
                if (accounts != null) {
                    AccountsList(accounts, c, ctx.host.name, onSwitch = { c.switchTo(it, ctx.modules.session) }, agentName = agentName,
                        onSession = { showingAll = false })
                } else {
                    CircularProgressIndicator()
                }
            }
        }
    }
}

/** The card: whose account, its number, name, plan, and the two limits. */
@Composable
fun AccountCardView(card: AccountCard?, loading: Boolean, problem: String?, agentName: (String) -> String,
                    onRefresh: () -> Unit, modifier: Modifier = Modifier) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Column(modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text((card?.title ?: "Claude account").uppercase(), style = MaterialTheme.typography.labelSmall, fontWeight = FontWeight.SemiBold,
                color = dim, maxLines = 1, modifier = Modifier.weight(1f).testTag("account.title"))
            if (card != null && card.total > 1u) Text("${card.total} accounts", style = MaterialTheme.typography.labelSmall, color = dim)
            IconButton(onClick = onRefresh, modifier = Modifier.size(32.dp).testTag("account.refresh")) {
                if (loading) CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                else Icon(Icons.Default.Refresh, "Check usage now", Modifier.size(16.dp))
            }
        }
        val acc = card?.account
        when {
            acc != null -> {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    AccountBadge(acc)
                    Column(Modifier.weight(1f)) {
                        Text(acc.label, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold, maxLines = 1,
                            overflow = TextOverflow.Ellipsis, modifier = Modifier.testTag("account.label"))
                        val note = card.note
                        val s = card.session
                        if (note != null) Text(note, style = MaterialTheme.typography.labelSmall, color = dim, maxLines = 1, modifier = Modifier.testTag("account.note"))
                        else if (s != null) Text(agentName(s), style = MaterialTheme.typography.labelSmall, color = dim, maxLines = 1)
                    }
                    acc.planLabel?.let { Tag(it) }
                    if (!acc.usageOk) Tag(acc.usageStatus, Red)
                }
                UsageMeter("5h", "5h limit", acc.fiveHour, compact = true)
                UsageMeter("7d", "7d limit", acc.sevenDay, compact = true)
            }
            card?.empty != null -> Text(card.empty!!, style = MaterialTheme.typography.bodySmall, color = dim, modifier = Modifier.testTag("account.empty"))
            problem == null -> Text("Loading…", style = MaterialTheme.typography.bodySmall, color = dim)
        }
        if (problem != null) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Icon(Icons.Default.Warning, null, Modifier.size(12.dp), tint = Warn)
                Text(problem, style = MaterialTheme.typography.labelSmall, color = Warn, maxLines = 2, modifier = Modifier.testTag("account.problem"))
            }
        }
    }
}

/** Every account on the host: limits, resets, pace, the sessions on it, and Make default. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun AccountsList(accounts: ClaudeAccounts, c: AccountController, hostName: String, onSwitch: (UInt) -> Unit,
                 agentName: (String) -> String, onSession: () -> Unit = {}) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    var confirming by remember { mutableStateOf<ClaudeAccount?>(null) }
    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
        c.switchProblem?.let {
            Text(it, color = Red, style = MaterialTheme.typography.bodySmall, modifier = Modifier.testTag("account.switchError"))
        }
        if (accounts.accounts.isEmpty()) {
            Text(if (accounts.cswap) "No accounts. Run cswap add on the host." else "cswap isn't installed on this host.",
                style = MaterialTheme.typography.bodySmall, color = dim)
        }
        for (acc in accounts.accounts) {
            val accent = MaterialTheme.colorScheme.primary
            Column(Modifier.fillMaxWidth().border(BorderStroke(1.dp, if (acc.active) accent else dim.copy(alpha = 0.3f)), RoundedCornerShape(10.dp))
                .padding(12.dp).testTag("account.row.${acc.number}"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    AccountBadge(acc, 26.dp)
                    Column(Modifier.weight(1f)) {
                        Text(acc.label, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        val email = acc.email
                        if (email != null && email != acc.label) Text(email, style = MaterialTheme.typography.labelSmall, color = dim, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    acc.planLabel?.let { Tag(it, accent) }
                    acc.planProblem?.let { Tag(it, Red) }
                    if (acc.disabled) Tag("disabled")
                    if (!acc.usageOk) Tag(acc.usageStatus, Red)
                }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    when {
                        acc.active -> Row(Modifier.testTag("account.default.${acc.number}"), verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Default.Check, null, Modifier.size(14.dp), tint = accent)
                            Text("Default", color = accent, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold)
                        }
                        c.switching == acc.number -> {
                            CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                            Text("Switching…", style = MaterialTheme.typography.labelMedium, color = dim)
                        }
                        else -> OutlinedButton(onClick = { confirming = acc }, enabled = c.switching == null,
                            modifier = Modifier.testTag("account.makeDefault.${acc.number}")) { Text("Make default") }
                    }
                }
                if (acc.fiveHour == null && acc.sevenDay == null && acc.scoped.isEmpty()) {
                    Text("No usage reported yet.", style = MaterialTheme.typography.labelSmall, color = dim)
                }
                if (acc.usageIsLastGood) Text("Showing the last good reading.", style = MaterialTheme.typography.labelSmall, color = Warn)
                acc.fiveHour?.let { UsageMeter("${acc.number}.5h", it.label, it, compact = false) }
                acc.sevenDay?.let { UsageMeter("${acc.number}.7d", it.label, it, compact = false) }
                acc.scoped.forEachIndexed { i, u -> UsageMeter("${acc.number}.s$i", u.label, u, compact = false) }
                if (acc.sessions.isNotEmpty()) {
                    Text("SESSIONS · ${acc.sessions.size}", style = MaterialTheme.typography.labelSmall, fontWeight = FontWeight.SemiBold, color = dim)
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        for (s in acc.sessions) {
                            Row(Modifier.clip(RoundedCornerShape(50)).background(dim.copy(alpha = 0.15f))
                                .clickable { c.focused = s.address; onSession() }
                                .padding(horizontal = 8.dp, vertical = 3.dp).testTag("account.session.${s.address}"),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                val who = agentName(s.address)
                                Text(if (s.name.isEmpty()) who else "$who · ${s.name}", style = MaterialTheme.typography.labelMedium, maxLines = 1)
                                if (s.pinned) Text("pinned", style = MaterialTheme.typography.labelSmall, color = accent)
                            }
                        }
                    }
                }
                Row {
                    acc.loginNote?.let { Text(it, style = MaterialTheme.typography.labelSmall, color = if (acc.loginExpiring) Warn else dim) }
                    Spacer(Modifier.weight(1f))
                    acc.usageRead?.let { Text(it, style = MaterialTheme.typography.labelSmall, color = dim) }
                }
            }
        }
        Text("“Make default” switches this host's default login. Sessions started with cswap run keep theirs.",
            style = MaterialTheme.typography.labelSmall, color = dim)
    }
    confirming?.let { acc ->
        AlertDialog(
            onDismissRequest = { confirming = null },
            title = { Text("Make ${acc.label} the default on $hostName?") },
            text = { Text("New Claude sessions on this host use it. Sessions started with cswap run keep theirs.") },
            confirmButton = {
                TextButton(onClick = { confirming = null; onSwitch(acc.number) }, modifier = Modifier.testTag("account.confirmSwitch")) { Text("Make default") }
            },
            dismissButton = { TextButton(onClick = { confirming = null }) { Text("Cancel") } },
        )
    }
}

/** One limit: label, percent, a bar (with a tick where steady use would be), reset and pace. */
@Composable
fun UsageMeter(id: String, label: String, usage: ClaudeUsage?, compact: Boolean) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val style = if (compact) MaterialTheme.typography.labelSmall else MaterialTheme.typography.labelMedium
    val color = usage?.let { levelColor(it.level) } ?: dim
    val desc = buildString {
        append(label).append(' ').append(usage?.let { "${it.pct}%" } ?: "—")
        usage?.resetsIn?.takeIf { it.isNotEmpty() }?.let { append(", resets in ").append(it) }
        usage?.paceText?.let { append(", ").append(it) }
    }
    Column(Modifier.fillMaxWidth().semantics(mergeDescendants = true) { contentDescription = desc }.testTag("account.meter.$id"),
        verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(label, style = style, color = if (compact) dim else MaterialTheme.colorScheme.onSurface, modifier = Modifier.weight(1f))
            if (!compact) usage?.paceText?.let {
                val pc = when (usage.pace) { UsagePace.USED_UP -> Red; UsagePace.RUNS_OUT -> Orange; UsagePace.AHEAD_OF_PACE -> Yellow; else -> Green }
                Text(it, style = style, color = pc)
            }
            Text(usage?.let { "${it.pct}%" } ?: "—", style = style, fontWeight = FontWeight.SemiBold, color = color)
            if (compact && usage != null && usage.resetsIn.isNotEmpty()) Text("resets in ${usage.resetsIn}", style = style, color = dim)
        }
        Box(Modifier.fillMaxWidth().height(if (compact) 4.dp else 6.dp).clip(RoundedCornerShape(3.dp)).background(dim.copy(alpha = 0.2f))) {
            val pct = (usage?.pct?.toInt() ?: 0) / 100f
            if (pct > 0f) Box(Modifier.fillMaxWidth(pct).fillMaxHeight().background(color))
            val e = usage?.expectedPct
            if (!compact && e != null && e > 0 && e < 100) {
                Box(Modifier.fillMaxWidth((e / 100).toFloat()).fillMaxHeight()) {
                    Box(Modifier.align(Alignment.CenterEnd).width(2.dp).fillMaxHeight().background(MaterialTheme.colorScheme.onSurface.copy(alpha = 0.7f)))
                }
            }
        }
        if (!compact) {
            Row {
                val reset = usage?.resetsIn?.takeIf { it.isNotEmpty() }?.let { r -> "resets in $r" + (usage.clock?.let { " · $it" } ?: "") } ?: "no reset reported"
                Text(reset, style = MaterialTheme.typography.labelSmall, color = dim, modifier = Modifier.weight(1f))
                usage?.expectedPct?.let { Text("steady use would be ${Math.round(it)}%", style = MaterialTheme.typography.labelSmall, color = dim) }
            }
        }
    }
}

@Composable
fun AccountBadge(acc: ClaudeAccount, size: Dp = 22.dp) {
    Box(Modifier.size(size).clip(CircleShape).background(if (acc.active) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.2f))
        .semantics { contentDescription = "Account ${acc.number}" + if (acc.active) ", the default" else "" },
        contentAlignment = Alignment.Center) {
        Text("${acc.number}", fontSize = (size.value * 0.5f).sp, fontWeight = FontWeight.SemiBold,
            color = if (acc.active) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun Tag(text: String, color: Color = MaterialTheme.colorScheme.onSurfaceVariant) {
    Text(text, style = MaterialTheme.typography.labelSmall, fontWeight = FontWeight.SemiBold, color = color, maxLines = 1,
        modifier = Modifier.clip(RoundedCornerShape(4.dp)).background(color.copy(alpha = 0.15f)).padding(horizontal = 5.dp, vertical = 1.dp))
}
