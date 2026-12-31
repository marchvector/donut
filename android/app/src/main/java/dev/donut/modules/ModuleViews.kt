package dev.donut.modules

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.CompareArrows
import androidx.compose.material.icons.automirrored.filled.ListAlt
import androidx.compose.material.icons.filled.AccountCircle
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Extension
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Group
import androidx.compose.material.icons.filled.HourglassTop
import androidx.compose.material.icons.filled.Layers
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material.icons.filled.ViewColumn
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material.icons.filled.Work
import androidx.compose.material.icons.filled.Tab
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import dev.donut.Host
import dev.donut.HubController
import dev.donut.modules.account.AccountModule
import dev.donut.modules.agents.AgentsModule
import dev.donut.modules.changes.ChangesModule
import dev.donut.modules.files.FilesModule
import dev.donut.modules.panes.PanesModule
import dev.donut.modules.setup.SetupModule
import dev.donut.modules.spaces.SpacesModule
import dev.donut.modules.tabs.TabsModule
import dev.donut.modules.workgithub.WorkGithubModule
import dev.donut.modules.workjira.WorkJiraModule
import uniffi.donut_ffi.ModuleState
import uniffi.donut_ffi.ModuleStatus
import uniffi.donut_ffi.PhoneTab

/** Where a module is drawn: a phone tab, or a large screen's column. */
enum class Placement { Phone, Column }

/** What a module may open outside itself: the app's existing screens. */
class ModuleNav(
    /** A terminal on the host: null the login shell, else a command (an hc attach). */
    val openTerminal: (command: String?) -> Unit,
    /** The existing file browser. */
    val openFiles: () -> Unit,
    /** The Host setup module for a module's setup action. */
    val openSetup: (ModuleStatus) -> Unit,
)

/**
 * What every module view gets (#71): its host, its status there (on, ready / unavailable /
 * checking, the hint and the setup action), the host's modules (settings, availability), the
 * host's live feed and the way out to the app's screens. A module keeps its own data and
 * controller in its own package (`modules/<id>/`), made from this; nothing else needs to change
 * to replace it. [agents] is the host's existing screen, which the Agents module shows until its
 * slice replaces it.
 */
class ModuleContext(
    val host: Host,
    val status: ModuleStatus,
    val modules: ModulesController,
    val hub: HubController,
    val placement: Placement,
    val nav: ModuleNav,
    val agents: @Composable () -> Unit,
) {
    val id: String get() = status.id
    /** One of this module's settings (its default until the person changes it). */
    fun setting(key: String): String = modules.value(id, key)
}

/**
 * The one place a module id becomes a view. A slice that builds a module replaces its
 * `modules/<id>/<Id>Module.kt`; a new module adds a registry entry in the core and one line here.
 */
@Composable
fun ModuleView(ctx: ModuleContext) {
    when (ctx.id) {
        "spaces" -> SpacesModule(ctx)
        "agents" -> AgentsModule(ctx)
        "tabs" -> TabsModule(ctx)
        "panes" -> PanesModule(ctx)
        "account" -> AccountModule(ctx)
        "files" -> FilesModule(ctx)
        "changes" -> ChangesModule(ctx)
        "work-github" -> WorkGithubModule(ctx)
        "work-jira" -> WorkJiraModule(ctx)
        "setup" -> SetupModule(ctx)
        else -> ModulePlaceholder(ctx, "This version of donut doesn't know this module.")
    }
}

/**
 * A module that isn't built yet: its name, what it will show, and, when the host lacks what it
 * needs, why (greyed) with a Set up action where one exists.
 */
@Composable
fun ModulePlaceholder(ctx: ModuleContext, detail: String, extra: @Composable () -> Unit = {}) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(ctx.status.title, style = MaterialTheme.typography.titleMedium,
            color = if (ctx.status.available) MaterialTheme.colorScheme.onSurface else dim)
        Text("${ctx.status.title} module (placeholder)", style = MaterialTheme.typography.labelSmall, color = dim,
            modifier = Modifier.testTag("module.placeholder.${ctx.id}"))
        Text(detail, style = MaterialTheme.typography.bodyMedium, color = dim)
        ModuleAvailability(ctx)
        extra()
    }
}

/** A module's hint (unavailable or still checking) and its Set up action, if any. */
@Composable
fun ModuleAvailability(ctx: ModuleContext) {
    val s = ctx.status
    val hint = s.hint ?: return
    if (s.state == ModuleState.READY) return
    val checking = s.state == ModuleState.CHECKING
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Icon(if (checking) Icons.Default.HourglassTop else Icons.Default.Warning, null, Modifier.size(16.dp),
            tint = if (checking) MaterialTheme.colorScheme.onSurfaceVariant else Warn)
        Text(hint, style = MaterialTheme.typography.bodySmall,
            color = if (checking) MaterialTheme.colorScheme.onSurfaceVariant else Warn,
            modifier = Modifier.testTag("module.hint.${s.id}"))
    }
    if (s.setupAction != null) {
        TextButton(onClick = { ctx.nav.openSetup(s) }, Modifier.testTag("module.setup.${s.id}")) { Text("Set up") }
    }
}

/** Orange that reads on donut's dark background (unavailable hints). */
val Warn = Color(0xFFFFB74D)

fun moduleIcon(id: String): ImageVector = when (id) {
    "spaces" -> Icons.Default.Layers
    "agents" -> Icons.Default.Group
    "tabs" -> Icons.Default.Tab
    "panes" -> Icons.Default.ViewColumn
    "account" -> Icons.Default.AccountCircle
    "files" -> Icons.Default.Folder
    "changes" -> Icons.AutoMirrored.Filled.CompareArrows
    "work-github" -> Icons.AutoMirrored.Filled.ListAlt
    "work-jira" -> Icons.Default.Checklist
    "setup" -> Icons.Default.Build
    else -> Icons.Default.Extension
}

fun tabIcon(t: PhoneTab): ImageVector = when (t) {
    PhoneTab.SPACES -> Icons.Default.Layers
    PhoneTab.AGENTS -> Icons.Default.Group
    PhoneTab.WORK -> Icons.Default.Work
    PhoneTab.MORE -> Icons.Default.MoreHoriz
}

/** The stable name UI tests and saved state use. */
val PhoneTab.key: String get() = name.lowercase()
