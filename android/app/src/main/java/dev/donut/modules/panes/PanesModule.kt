package dev.donut.modules.panes

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.OpenInFull
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.donut.modules.ModuleContext
import dev.donut.modules.spaces.HerdrController
import dev.donut.modules.spaces.HerdrNotice
import dev.donut.modules.spaces.HerdrStatusDot
import dev.donut.modules.spaces.herdrOf
import uniffi.donut_ffi.HerdrPane

/**
 * Panes (#73): the selected tab's panes. `layout` single: one at a time, with a switcher and a
 * swipe between them; split: every pane of the tab, stacked. Each has a header (name, status,
 * folder, zoom) over a peek of its screen; zoom opens the pane's terminal full screen. Focus and
 * zoom are phone-local: herdr-app's own focus and layout are never changed from here.
 */
@Composable
fun PanesModule(ctx: ModuleContext) {
    val c = herdrOf(ctx)
    val v = c.view(ctx)
    val panes = v?.panes.orEmpty()
    val tab = v?.strip?.firstOrNull { it.active }
    val index = panes.indexOfFirst { it.active }.coerceAtLeast(0)
    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        HerdrNotice(v, c, ctx)
        if (tab != null && panes.isNotEmpty()) {
            if (ctx.setting("layout") == "single") {
                if (panes.size > 1) {
                    Row(Modifier.horizontalScroll(rememberScrollState()).testTag("panes.switcher"), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        panes.forEachIndexed { n, p ->
                            FilterChip(selected = n == index, onClick = { c.local { it.selectPane(tab.id, p.id) } },
                                label = { Text(p.label, maxLines = 1, overflow = TextOverflow.Ellipsis) })
                        }
                    }
                }
                val pager = rememberPagerState(initialPage = index) { panes.size }
                LaunchedEffect(index, panes.size) { if (pager.currentPage != index && index < panes.size) pager.scrollToPage(index) }
                // The effect outlives this composition: read the panes as they are now, not as
                // they were when it started (a pane added or closed shifts the pages).
                val current by rememberUpdatedState(panes)
                LaunchedEffect(pager, tab.id) {
                    snapshotFlow { pager.settledPage }.collect { page ->
                        current.getOrNull(page)?.let { p -> if (!p.active) c.local { it.selectPane(tab.id, p.id) } }
                    }
                }
                HorizontalPager(pager, modifier = Modifier.fillMaxWidth().testTag("panes.pager")) { page ->
                    PaneCard(ctx, panes[page], tab.id, c)
                }
            } else {
                panes.forEach { p -> PaneCard(ctx, p, tab.id, c) }
            }
        } else if (v?.loaded == true && v.spaces.isNotEmpty()) {
            Text("This tab has no panes yet.", color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Lines kept, everything else that is a control or format character (bidi overrides) dropped. */
internal fun cleanScreen(s: String): String {
    val out = StringBuilder()
    var i = 0
    while (i < s.length) {
        val cp = s.codePointAt(i)
        val t = Character.getType(cp)
        if (cp == '\n'.code || (t != Character.CONTROL.toInt() && t != Character.FORMAT.toInt())) out.appendCodePoint(cp)
        i += Character.charCount(cp)
    }
    return out.toString()
}

@Composable
private fun PaneCard(ctx: ModuleContext, p: HerdrPane, tab: String, c: HerdrController) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    var screen by remember(p.terminal) { mutableStateOf("") }
    LaunchedEffect(p.terminal) {
        val t = p.terminal ?: return@LaunchedEffect
        // The host's screen text is untrusted: capped, without control or bidi characters.
        val s = cleanScreen(runCatching { ctx.hub.peek(t) }.getOrDefault("").takeLast(16_384))
        screen = s.split('\n').takeLast(14).joinToString("\n")
    }
    Column(
        Modifier.fillMaxWidth()
            .background(if (p.active) MaterialTheme.colorScheme.primary.copy(alpha = 0.06f) else MaterialTheme.colorScheme.surface, RoundedCornerShape(8.dp))
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        // Picking a pane focuses it: Files, Changes and Account follow (phone-local).
        Row(Modifier.testTag("panes.header.${p.label}").clickable { c.local { it.selectPane(tab, p.id) } }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(if (p.isAgent) Icons.Filled.AutoAwesome else Icons.Filled.Terminal, null, tint = if (p.isAgent) MaterialTheme.colorScheme.primary else dim,
                modifier = Modifier.size(18.dp))
            Column(Modifier.weight(1f)) {
                Text(p.label, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                p.folder?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = dim, maxLines = 1) }
            }
            HerdrStatusDot(p.status)
            val t = p.terminal
            if (t != null) {
                IconButton(onClick = {
                    c.local { it.selectPane(tab, p.id) }
                    ctx.nav.openTerminal(ctx.hub.attachCommand(t))
                }, modifier = Modifier.testTag("panes.zoom.${p.label}")) { Icon(Icons.Filled.OpenInFull, "Zoom") }
            }
        }
        when {
            p.module != null -> Text("A herdr-app ${p.module} pane: not shown on the phone.", style = MaterialTheme.typography.bodySmall, color = dim)
            p.terminal != null -> Text(screen.ifEmpty { " " }, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, maxLines = 14,
                modifier = Modifier.fillMaxWidth().background(dim.copy(alpha = 0.08f), RoundedCornerShape(6.dp)).padding(8.dp).testTag("panes.peek.${p.label}"))
            else -> Text("No terminal in this pane.", style = MaterialTheme.typography.bodySmall, color = dim)
        }
    }
}
