package dev.donut.modules.tabs

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AddCircleOutline
import androidx.compose.material.icons.filled.UnfoldMore
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.donut.modules.ModuleContext
import dev.donut.modules.spaces.Herdr
import dev.donut.modules.spaces.HerdrController
import dev.donut.modules.spaces.HerdrNotice
import dev.donut.modules.spaces.HerdrStatusDot
import dev.donut.modules.spaces.herdrOf
import uniffi.donut_ffi.HerdrSpace
import uniffi.donut_ffi.HerdrStatus
import uniffi.donut_ffi.HerdrTab

/** Tabs shown in the strip before the rest go behind the overflow menu. */
private const val STRIP_MAX = 6

/**
 * Tabs (#73): the selected space's tabs as herdr-app's tab strip (number, label, status; the rest
 * behind an overflow menu), the space picker, and New tab / New agent into this space
 * (`terminal.run` with herdr.space / herdr.tab labels; herdr-app adopts it). A split tab's panes
 * get a switcher under the strip when `split_panes` is on. Selecting is phone-local; tabs are
 * never renamed, moved, closed or split from here.
 */
@Composable
fun TabsModule(ctx: ModuleContext) {
    val c = herdrOf(ctx)
    val v = c.view(ctx)
    val space = v?.spaces?.firstOrNull { it.id == v.activeSpace }
    var askPrompt by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        HerdrNotice(v, c, ctx)
        if (v != null && space != null) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                SpacePicker(v.spaces, space, c, Modifier.weight(1f))
                NewMenu(c, space) { askPrompt = true }
            }
            Strip(v.strip, space, c)
            val tab = v.strip.firstOrNull { it.active }
            if (tab != null && tab.panesListed) {
                val i = tab.panes.indexOfFirst { it.id == v.activePane }.coerceAtLeast(0)
                Row(Modifier.horizontalScroll(rememberScrollState()).testTag("tabs.panes"), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    tab.panes.forEachIndexed { n, p ->
                        FilterChip(selected = n == i, onClick = { c.local { it.selectPane(tab.id, p.id) } }, modifier = Modifier.testTag("tabs.pane.${p.label}"),
                            label = { Text(p.label, maxLines = 1, overflow = TextOverflow.Ellipsis) })
                    }
                }
            }
            if (tab != null && tab.pending) {
                Text("Starting… herdr-app hasn't added it to the layout yet.", style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.testTag("tabs.pending"))
            }
        }
    }
    if (askPrompt && space != null) NewAgentDialog(onDismiss = { askPrompt = false }) { prompt ->
        askPrompt = false
        c.newTab(space.id, agent = true, prompt = prompt)
    }
}

@Composable
private fun SpacePicker(spaces: List<HerdrSpace>, space: HerdrSpace, c: HerdrController, modifier: Modifier) {
    var open by remember { mutableStateOf(false) }
    Box(modifier) {
        Row(Modifier.clickable { open = true }.testTag("tabs.space").padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.width(4.dp).height(18.dp).background(Herdr.color(space.color), RoundedCornerShape(2.dp)))
            Text(space.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Icon(Icons.Filled.UnfoldMore, "Pick a space", modifier = Modifier.size(16.dp))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            spaces.forEach { s ->
                DropdownMenuItem(text = { Text(s.machine?.let { "${s.name} ($it)" } ?: s.name) }, modifier = Modifier.testTag("tabs.space.${s.name}"),
                    onClick = { open = false; c.local { it.selectSpace(s.id) } })
            }
        }
    }
}

@Composable
private fun NewMenu(c: HerdrController, space: HerdrSpace, askAgent: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }, enabled = !c.starting, modifier = Modifier.testTag("tabs.new")) {
            if (c.starting) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
            else Icon(Icons.Filled.AddCircleOutline, "New")
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            DropdownMenuItem(text = { Text("New tab") }, modifier = Modifier.testTag("tabs.new.shell"),
                onClick = { open = false; c.newTab(space.id, agent = false, prompt = "") })
            DropdownMenuItem(text = { Text("New agent…") }, modifier = Modifier.testTag("tabs.new.agent"),
                onClick = { open = false; askAgent() })
        }
    }
}

@Composable
private fun NewAgentDialog(onDismiss: () -> Unit, onStart: (String) -> Unit) {
    var prompt by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("New agent") },
        text = {
            Column {
                Text("Starts Claude in a new tab of this space.", style = MaterialTheme.typography.bodySmall)
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(prompt, { prompt = it }, placeholder = { Text("What should it do?") }, modifier = Modifier.testTag("tabs.new.prompt"))
            }
        },
        confirmButton = { TextButton(onClick = { onStart(prompt) }, modifier = Modifier.testTag("tabs.new.start")) { Text("Start") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun Strip(tabs: List<HerdrTab>, space: HerdrSpace, c: HerdrController) {
    val shown = tabs.take(STRIP_MAX)
    val rest = tabs.drop(STRIP_MAX)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            shown.forEach { t -> Chip(t) { c.local { it.selectTab(space.id, t.id) } } }
        }
        if (rest.isNotEmpty()) {
            var open by remember { mutableStateOf(false) }
            Box {
                Text("+${rest.size}", style = MaterialTheme.typography.labelLarge,
                    modifier = Modifier.background(chipColor(rest.any { it.active }), RoundedCornerShape(50)).clickable { open = true }
                        .testTag("tabs.overflow").padding(horizontal = 10.dp, vertical = 5.dp))
                DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                    rest.forEach { t ->
                        DropdownMenuItem(text = { Text("${t.index} ${t.label}" + if (t.status == HerdrStatus.BLOCKED) " · needs you" else "") },
                            onClick = { open = false; c.local { it.selectTab(space.id, t.id) } })
                    }
                }
            }
        }
    }
}

@Composable
private fun chipColor(active: Boolean): Color =
    if (active) MaterialTheme.colorScheme.primary.copy(alpha = 0.25f) else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.08f)

@Composable
private fun Chip(t: HerdrTab, onClick: () -> Unit) {
    Row(
        Modifier.background(chipColor(t.active), RoundedCornerShape(50)).clickable(onClick = onClick)
            .semantics { selected = t.active; stateDescription = Herdr.word(t.status) }
            .testTag("tabs.tab.${t.label}").padding(horizontal = 10.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text("${t.index}", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(t.label, style = MaterialTheme.typography.bodyMedium, fontStyle = if (t.pending) FontStyle.Italic else FontStyle.Normal, maxLines = 1)
        if (t.status == HerdrStatus.BLOCKED || t.status == HerdrStatus.DONE) HerdrStatusDot(t.status)
    }
}
