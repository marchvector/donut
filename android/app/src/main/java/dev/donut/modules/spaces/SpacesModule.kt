package dev.donut.modules.spaces

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.UnfoldLess
import androidx.compose.material.icons.filled.UnfoldMore
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.donut.modules.ModuleContext
import uniffi.donut_ffi.HerdrGit
import uniffi.donut_ffi.HerdrSpace
import uniffi.donut_ffi.HerdrTab

/**
 * Spaces (#72): herdr-app's spaces from the host's `herdr-app` doc and its other machines', as
 * nest-side draws them: a colour (or letter) mark, the name, the repo and branch, nested spaces
 * under their parent (~/.herdr-nest.json), and per `space_tabs` the space's tabs, with a split
 * tab's panes under it per the Tabs module's `split_panes`. Tapping selects (phone-local); the
 * layout is never changed from here.
 */
@Composable
fun SpacesModule(ctx: ModuleContext) {
    val c = herdrOf(ctx)
    val v = c.view(ctx)
    val letters = ctx.setting("space_marks") == "letter"
    val click = ctx.setting("space_tabs") == "click"
    Column(Modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("spaces.list")) {
        Box(Modifier.padding(horizontal = 16.dp)) { HerdrNotice(v, c, ctx) }
        v?.spaces?.forEach { s -> SpaceRow(s, letters, click, c) }
        v?.skipped?.takeIf { it > 0u }?.let {
            Text("$it unreadable entries skipped", style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(horizontal = 16.dp))
        }
    }
}

@Composable
private fun SpaceRow(s: HerdrSpace, letters: Boolean, clickTabs: Boolean, c: HerdrController) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val indent = (16 + s.depth.toInt() * 18).dp
    Row(
        Modifier.fillMaxWidth()
            .background(if (s.active) MaterialTheme.colorScheme.primary.copy(alpha = 0.12f) else androidx.compose.ui.graphics.Color.Transparent)
            .clickable { c.local { it.selectSpace(s.id) } }
            .semantics { selected = s.active }
            .testTag("spaces.row.${s.name}")
            .padding(start = indent, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (letters) {
            Box(Modifier.size(22.dp).background(Herdr.color(s.color).copy(alpha = 0.3f), RoundedCornerShape(5.dp)), contentAlignment = Alignment.Center) {
                Text(s.letter, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Bold)
            }
        } else {
            Box(Modifier.width(5.dp).height(26.dp).background(Herdr.color(s.color), RoundedCornerShape(2.dp)))
        }
        Column(Modifier.weight(1f)) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(s.name, fontWeight = if (s.active) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1, overflow = TextOverflow.Ellipsis)
                s.machine?.let { Text(it, style = MaterialTheme.typography.labelSmall, color = dim) }
            }
            (s.gitTail ?: s.git?.let { g -> listOfNotNull(g.repo, g.branch).joinToString(" · ") })?.let {
                Text(it, style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.testTag("spaces.git.${s.name}"))
            }
        }
        s.git?.takeIf { it.ahead + it.behind > 0u }?.let { Text(aheadBehind(it), style = MaterialTheme.typography.labelSmall, color = dim) }
        HerdrStatusDot(s.status)
        if (s.kids > 0u) {
            IconButton(onClick = { c.local { it.toggleSpaceFold(s.id) } }, modifier = Modifier.testTag("spaces.fold.${s.name}")) {
                Icon(if (s.folded) Icons.Filled.UnfoldMore else Icons.Filled.UnfoldLess, if (s.folded) "Show nested spaces" else "Hide nested spaces")
            }
        }
        if (clickTabs && s.tabs.size > 1) {
            IconButton(onClick = { c.local { it.toggleTabs(s.id) } }, modifier = Modifier.testTag("spaces.tabs.${s.name}")) {
                Icon(if (s.tabsListed) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore, if (s.tabsListed) "Hide tabs" else "Show tabs")
            }
        }
    }
    if (s.tabsListed) s.tabs.forEach { t -> TabLine(s, t, c) }
}

@Composable
private fun TabLine(s: HerdrSpace, t: HerdrTab, c: HerdrController) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val indent = (48 + s.depth.toInt() * 18).dp
    Row(
        Modifier.fillMaxWidth().clickable { c.local { it.selectTab(s.id, t.id) } }.testTag("spaces.tab.${t.label}")
            .padding(start = indent, end = 16.dp, top = 5.dp, bottom = 5.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text("${t.index}", style = MaterialTheme.typography.labelSmall, color = dim)
        Text(t.label, style = MaterialTheme.typography.bodyMedium, fontStyle = if (t.pending) FontStyle.Italic else FontStyle.Normal,
            maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        HerdrStatusDot(t.status)
    }
    if (t.panesListed) t.panes.forEach { p ->
        Row(
            Modifier.fillMaxWidth().clickable { c.local { it.selectTab(s.id, t.id); it.selectPane(t.id, p.id) } }
                .testTag("spaces.pane.${p.label}").padding(start = indent + 20.dp, end = 16.dp, top = 3.dp, bottom = 3.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(p.label, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            Spacer(Modifier.width(8.dp))
            HerdrStatusDot(p.status)
        }
    }
}

private fun aheadBehind(g: HerdrGit) = listOfNotNull(if (g.ahead > 0u) "↑${g.ahead}" else null, if (g.behind > 0u) "↓${g.behind}" else null).joinToString(" ")
