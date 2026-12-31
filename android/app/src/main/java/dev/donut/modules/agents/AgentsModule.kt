package dev.donut.modules.agents

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.SubdirectoryArrowRight
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.donut.modules.ModuleContext
import dev.donut.modules.spaces.Herdr
import dev.donut.modules.spaces.HerdrController
import dev.donut.modules.spaces.HerdrNotice
import dev.donut.modules.spaces.HerdrStatusDot
import dev.donut.modules.spaces.herdrOf
import uniffi.donut_ffi.HerdrAgent
import uniffi.donut_ffi.HerdrEntryKind
import uniffi.donut_ffi.HerdrStatus

/**
 * Agents (#72): with a herdr-app layout on the host, nest-side's agents list: "Agents N · K need
 * you", sorted by priority (needs you, done, working, idle, then the latest change) or grouped by
 * space, each with its icon, title (space and tab), machine, age and status; helpers an agent
 * started (hc's `parent`) and agents nested under it by hand (`nest.parent`) under it, folded per
 * `helpers`; pinned agents first (a `herdr.pinned` label, shared with herdr-app). Tapping opens
 * the agent's terminal. Without a herdr-app layout, the host's own screen as before.
 */
@Composable
fun AgentsModule(ctx: ModuleContext) {
    // herdr-app's layout on the host (the capability probe's fact).
    var hostTools by rememberSaveable { mutableStateOf(false) }
    if (ctx.modules.facts?.herdrAppDoc != true) {
        ctx.agents()
    } else if (hostTools) {
        // The host's own screen (start agent, layouts, focus, files, forwards), one tap back.
        Column(Modifier.fillMaxSize()) {
            TextButton(onClick = { hostTools = false }, modifier = Modifier.testTag("agents.back")) { Text("Back to agents") }
            Box(Modifier.weight(1f)) { ctx.agents() }
        }
    } else {
        HerdrAgentsList(ctx) { hostTools = true }
    }
}

@Composable
private fun HerdrAgentsList(ctx: ModuleContext, openHostTools: () -> Unit) {
    val c = herdrOf(ctx)
    val v = c.view(ctx)
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).testTag("agents.list")) {
        if (v != null && v.loaded) {
            val n = v.needYou.toInt()
            Text(
                "Agents ${v.agents}" + if (n > 0) " · $n need${if (n == 1) "s" else ""} you" else "",
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 10.dp).testTag("agents.header"),
            )
        }
        Box(Modifier.padding(horizontal = 16.dp)) { HerdrNotice(v, c, ctx) }
        v?.groups?.forEach { g ->
            Text(
                if (g.count.toInt() == g.entries.size) g.title else "${g.title} · ${g.count}",
                style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold,
                color = if (g.state == HerdrStatus.BLOCKED) Color(0xFFFFA726) else dim,
                modifier = Modifier.padding(start = 16.dp, top = 14.dp, bottom = 4.dp).semantics { heading() }.testTag("agents.group.${g.title}"),
            )
            g.entries.forEach { a -> AgentLine(ctx, a, c) }
        }
        TextButton(onClick = openHostTools, modifier = Modifier.padding(8.dp).testTag("agents.hostTools")) { Text("Host tools") }
    }
}

@Composable
private fun AgentLine(ctx: ModuleContext, a: HerdrAgent, c: HerdrController) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Row(
        Modifier.fillMaxWidth().padding(start = (16 + a.depth.toInt() * 18).dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f)
                .clickable { select(a, c); ctx.nav.openTerminal(ctx.hub.attachCommand(a.address)) }
                .semantics { stateDescription = Herdr.word(a.shown) }
                .testTag("agents.row.${a.address}")
                .padding(vertical = 7.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            val icon = when {
                a.kind != HerdrEntryKind.AGENT && a.isAgent -> Icons.Filled.SubdirectoryArrowRight
                a.isAgent -> Icons.Filled.AutoAwesome
                else -> Icons.Filled.Terminal
            }
            Icon(icon, null, tint = if (a.kind == HerdrEntryKind.AGENT) MaterialTheme.colorScheme.primary else dim, modifier = Modifier.size(18.dp))
            Column(Modifier.weight(1f)) {
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(a.title, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    a.machine?.let { Text(it, style = MaterialTheme.typography.labelSmall, color = dim) }
                }
                a.detail?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            }
            Text(Herdr.age(a.sinceMs), style = MaterialTheme.typography.labelSmall, color = dim)
            HerdrStatusDot(a.shown)
        }
        if (a.helperCount > 0u) {
            IconButton(onClick = { c.local { it.setFold(a.address, !a.folded) } }, enabled = !a.forced, modifier = Modifier.testTag("agents.fold.${a.address}")) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("${a.helperCount}", style = MaterialTheme.typography.labelSmall)
                    Icon(if (a.folded) Icons.Filled.ChevronRight else Icons.Filled.ExpandMore,
                        if (a.folded) "Show ${a.helperCount} helpers" else "Hide helpers", modifier = Modifier.size(16.dp))
                }
            }
        }
        if (a.kind == HerdrEntryKind.AGENT || a.pinned) {
            IconButton(onClick = { c.setPinned(a.address, !a.pinned) }, modifier = Modifier.testTag("agents.pin.${a.address}")) {
                Icon(if (a.pinned) Icons.Filled.PushPin else Icons.Outlined.PushPin, if (a.pinned) "Unpin" else "Pin", modifier = Modifier.size(18.dp))
            }
        }
    }
}

/** Opening an agent selects where it lives, so Tabs and Panes follow (phone-local). */
private fun select(a: HerdrAgent, c: HerdrController) {
    val s = a.spaceId ?: return
    c.local { p ->
        val t = a.tabId
        if (t != null) {
            p.selectTab(s, t)
            a.paneId?.let { p.selectPane(t, it) }
        } else {
            p.selectSpace(s)
        }
    }
}
