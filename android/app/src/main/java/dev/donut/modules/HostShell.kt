package dev.donut.modules

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Extension
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material.icons.filled.Dns
import androidx.compose.material.icons.filled.SettingsEthernet
import androidx.compose.material.icons.filled.Work
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import dev.donut.AdaptiveTopBar
import dev.donut.BarAction
import dev.donut.ForwardsScreen
import dev.donut.Host
import dev.donut.HubController
import dev.donut.modules.settings.ModuleSettingsScreen
import dev.donut.modules.settings.ModulesScreen
import dev.donut.modules.setup.SetupModule
import uniffi.donut_ffi.ModuleState
import uniffi.donut_ffi.ModuleStatus
import uniffi.donut_ffi.PhoneTab
import uniffi.donut_ffi.ShellTab

/**
 * A host's screen, driven by its modules (#71, docs/MODULES.md), the twin of
 * ios/Donut/Modules/HostShell.swift. Where each module goes comes from the core
 * (`HostModules.shell()`), so both apps place them alike: a phone gets a bottom bar (Spaces ·
 * Agents · Work · More, each only while it holds a module that is on; More always); a tablet or
 * an unfolded foldable gets main-plus's three columns ([WideHostShell]). The Agents module is the
 * existing host screen ([agents]), so everything it reached is still one tap away.
 */
@Composable
fun PhoneHostShell(host: Host, hub: HubController, modules: ModulesController, nav: ModuleNav, forceAgents: Boolean,
                   agents: @Composable () -> Unit) {
    var tab by rememberSaveable(host.id) { mutableStateOf<String?>(null) }
    var sub by remember(host.id) { mutableStateOf<Sub?>(null) }
    // A link into the host's screen (Forwards, Focus) lands on Agents, which opens it.
    LaunchedEffect(forceAgents) { if (forceAgents) { tab = PhoneTab.AGENTS.key; sub = null } }
    val subNav = ModuleNav(nav.openTerminal, nav.openFiles) { sub = Sub.Setup(it) }
    sub?.let { s ->
        BackHandler { sub = s.parent }
        SubScreen(s, host, hub, modules, subNav, agents, onOpen = { sub = it }, onBack = { sub = s.parent })
        return
    }
    val plan = modules.shell
    val shown = plan.phoneTabs.firstOrNull { it.tab.key == tab } ?: plan.phoneTabs.firstOrNull { it.tab == plan.defaultTab } ?: plan.phoneTabs.first()
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f).fillMaxWidth().consumeWindowInsets(WindowInsets.navigationBars)) {
            when (shown.tab) {
                PhoneTab.MORE -> MoreList(host, shown.modules, onOpen = { sub = it })
                else -> TabModules(host, hub, modules, subNav, agents, shown, Placement.Phone)
            }
        }
        NavigationBar(Modifier.testTag("shell.bar")) {
            plan.phoneTabs.forEach { t ->
                // A tab whose every module is unavailable is greyed (it still opens, to say why).
                val usable = t.tab == PhoneTab.MORE || t.modules.any { it.state != ModuleState.UNAVAILABLE }
                NavigationBarItem(
                    selected = t.tab == shown.tab,
                    onClick = { tab = t.tab.key },
                    icon = { Icon(tabIcon(t.tab), null) },
                    label = { Text(t.title) },
                    modifier = Modifier.testTag("shell.tab.${t.tab.key}")
                        .semantics { if (!usable) stateDescription = "Not available on this host" },
                    colors = if (usable) androidx.compose.material3.NavigationBarItemDefaults.colors()
                    else androidx.compose.material3.NavigationBarItemDefaults.colors(
                        unselectedIconColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                        unselectedTextColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f)),
                )
            }
        }
    }
}

/** A screen opened from More or a module, over the shell (Back returns to [parent]). */
sealed interface Sub {
    val parent: Sub?
    data class Module(val status: ModuleStatus) : Sub { override val parent: Sub? = null }
    data object Modules : Sub { override val parent: Sub? = null }
    data class ModuleSettings(val id: String) : Sub { override val parent: Sub = Modules }
    data class Setup(val status: ModuleStatus, override val parent: Sub? = null) : Sub
    data object HostTools : Sub { override val parent: Sub? = null }
    data object Forwards : Sub { override val parent: Sub? = null }
}

@Composable
private fun SubScreen(s: Sub, host: Host, hub: HubController, modules: ModulesController, nav: ModuleNav,
                      agents: @Composable () -> Unit, onOpen: (Sub) -> Unit, onBack: () -> Unit) {
    when (s) {
        Sub.HostTools -> agents()
        Sub.Forwards -> ForwardsScreen(host, onBack)
        Sub.Modules -> ModulesScreen(modules, onBack = onBack, onSettings = { onOpen(Sub.ModuleSettings(it)) },
            onSetup = { onOpen(Sub.Setup(it, Sub.Modules)) })
        is Sub.ModuleSettings -> ModuleSettingsScreen(s.id, modules, onBack)
        is Sub.Module, is Sub.Setup -> {
            val status = (s as? Sub.Module)?.status ?: (s as Sub.Setup).status
            // The live status (a probe may have finished since this opened).
            val live = modules.status(status.id) ?: status
            Column(Modifier.fillMaxSize()) {
                AdaptiveTopBar(title = if (s is Sub.Setup) "Host setup" else live.title, navigation = BarAction("Back", "sub.back", onClick = onBack),
                    actions = emptyList())
                Box(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                    if (s is Sub.Setup) {
                        val setup = modules.status("setup") ?: live
                        // The action it was opened for, not the live one: a finished setup re-checks the
                        // host, which moves the module on to its next action (install gh, then sign in),
                        // and the flow must stay to show its result.
                        SetupModule(ModuleContext(host, setup, modules, hub, Placement.Phone, nav, agents), action = status.setupAction)
                    } else {
                        ModuleView(ModuleContext(host, live, modules, hub, Placement.Phone, nav, agents))
                    }
                }
            }
        }
    }
}

/**
 * A tab's modules: one fills the tab; several get a segmented switch at the top (Spaces · Tabs ·
 * Panes, GitHub · Jira).
 */
@Composable
fun TabModules(host: Host, hub: HubController, modules: ModulesController, nav: ModuleNav, agents: @Composable () -> Unit,
               tab: ShellTab, placement: Placement) {
    TabModules(host, hub, modules, nav, agents, tab.modules, placement, key = tab.tab.key)
}

/** Modules that fill their space and scroll themselves (a lazy list): a tab mustn't wrap them in a
 *  scroll of its own, which measures them with an infinite height and crashes. */
private val SELF_SCROLLING = setOf("agents", "work-github", "work-jira")

@Composable
fun TabModules(host: Host, hub: HubController, modules: ModulesController, nav: ModuleNav, agents: @Composable () -> Unit,
               entries: List<ModuleStatus>, placement: Placement, key: String) {
    var picked by rememberSaveable(host.id, key) { mutableStateOf<String?>(null) }
    val shown = entries.firstOrNull { it.id == picked } ?: entries.firstOrNull() ?: return
    Column(Modifier.fillMaxSize()) {
        if (entries.size > 1) {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp).testTag("shell.picker")) {
                entries.forEachIndexed { i, s ->
                    SegmentedButton(selected = s.id == shown.id, onClick = { picked = s.id },
                        shape = SegmentedButtonDefaults.itemShape(i, entries.size),
                        modifier = Modifier.testTag("shell.pick.${s.id}")) { Text(s.title, maxLines = 1) }
                }
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            if (shown.id in SELF_SCROLLING) ModuleView(ModuleContext(host, shown, modules, hub, placement, nav, agents))
            else Box(Modifier.verticalScroll(rememberScrollState())) {
                ModuleView(ModuleContext(host, shown, modules, hub, placement, nav, agents))
            }
        }
    }
}

/** The phone's More tab: its modules (greyed with their hint), the host's own tools, and Settings. */
@Composable
private fun MoreList(host: Host, entries: List<ModuleStatus>, onOpen: (Sub) -> Unit) {
    Column(Modifier.fillMaxSize()) {
        AdaptiveTopBar(title = host.name, navigation = null, actions = emptyList())
        LazyColumn(Modifier.weight(1f).testTag("more.list")) {
            items(entries, key = { it.id }) { s ->
                ModuleRow(s, Modifier.clickable { onOpen(Sub.Module(s)) }.testTag("more.${s.id}"))
            }
            item { HorizontalDivider() }
            item { SectionTitle("Host") }
            item {
                ListItem(headlineContent = { Text("Host tools") }, leadingContent = { Icon(Icons.Default.Dns, null) },
                    modifier = Modifier.clickable { onOpen(Sub.HostTools) }.testTag("more.host"))
            }
            item {
                ListItem(headlineContent = { Text("Port forwards") }, leadingContent = { Icon(Icons.Default.SettingsEthernet, null) },
                    modifier = Modifier.clickable { onOpen(Sub.Forwards) }.testTag("more.forwards"))
            }
            item { SectionTitle("Settings") }
            item {
                ListItem(headlineContent = { Text("Modules") }, leadingContent = { Icon(Icons.Default.Extension, null) },
                    modifier = Modifier.clickable { onOpen(Sub.Modules) }.testTag("more.modules"))
            }
        }
    }
}

@Composable
private fun SectionTitle(text: String) {
    Text(text, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(start = 16.dp, top = 16.dp, bottom = 4.dp))
}

/** A module's name and icon, greyed with its hint when it can't work on this host. */
@Composable
fun ModuleRow(s: ModuleStatus, modifier: Modifier = Modifier) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val off = s.state == ModuleState.UNAVAILABLE
    ListItem(
        headlineContent = { Text(s.title, color = if (off) dim else MaterialTheme.colorScheme.onSurface) },
        supportingContent = s.hint?.takeIf { s.state != ModuleState.READY }?.let { h -> { Text(h, color = dim, maxLines = 2) } },
        leadingContent = { Icon(moduleIcon(s.id), null, tint = if (off) dim else MaterialTheme.colorScheme.onSurface) },
        modifier = modifier,
    )
}

/**
 * main-plus's three columns at tablet width: the sidebar (spaces, agents, the account card), the
 * centre (tab strip and pane, with Files or Changes beside it), and the Work panel on the right.
 * In portrait, or when three columns don't fit (core `shellWorkPlacement`, as on iPad), Work opens
 * in a bottom sheet from the toolbar instead, so the centre keeps its width.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun WideHostShell(host: Host, hub: HubController, modules: ModulesController, nav: ModuleNav, widthDp: Int, heightDp: Int,
                  agents: @Composable () -> Unit) {
    var side by rememberSaveable(host.id) { mutableStateOf<String?>(null) }
    val workSheet = uniffi.donut_ffi.shellWorkPlacement(widthDp.toUInt(), heightDp.toUInt()) == uniffi.donut_ffi.WorkPlacement.SHEET
    // The column starts open; the sheet starts closed.
    var showWork by rememberSaveable(host.id, workSheet) { mutableStateOf(!workSheet) }
    var sub by remember(host.id) { mutableStateOf<Sub?>(null) }
    var menu by remember { mutableStateOf(false) }
    val subNav = ModuleNav(nav.openTerminal, nav.openFiles) { sub = Sub.Setup(it) }
    sub?.let { s ->
        BackHandler { sub = s.parent }
        SubScreen(s, host, hub, modules, subNav, agents, onOpen = { sub = it }, onBack = { sub = s.parent })
        return
    }
    val plan = modules.shell
    fun ctx(s: ModuleStatus) = ModuleContext(host, s, modules, hub, Placement.Column, subNav, agents)
    Column(Modifier.fillMaxSize()) {
        // The shell's own toolbar: Files / Changes beside the pane, the Work panel, and the menu.
        Surface(tonalElevation = 2.dp) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Modules", style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f).padding(start = 8.dp))
                plan.side.forEach { s ->
                    IconButton(onClick = { side = if (side == s.id) null else s.id }, Modifier.testTag("shell.side.${s.id}")) {
                        Icon(moduleIcon(s.id), s.title)
                    }
                }
                if (plan.right.isNotEmpty()) {
                    IconButton(onClick = { showWork = !showWork },
                        Modifier.testTag("shell.work").semantics { stateDescription = if (workSheet) "sheet" else "column" }) {
                        Icon(Icons.Default.Work, "Work")
                    }
                }
                Box {
                    IconButton(onClick = { menu = true }, Modifier.testTag("shell.menu")) { Icon(Icons.Default.MoreVert, "Menu") }
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        plan.menu.forEach { s ->
                            DropdownMenuItem(text = { Text(s.title) }, onClick = { menu = false; sub = Sub.Module(s) },
                                modifier = Modifier.testTag("shell.menu.${s.id}"))
                        }
                        DropdownMenuItem(text = { Text("Modules…") }, onClick = { menu = false; sub = Sub.Modules },
                            modifier = Modifier.testTag("shell.menu.modules"))
                        DropdownMenuItem(text = { Text("Shell") }, leadingIcon = { Icon(Icons.Default.Terminal, null) },
                            onClick = { menu = false; nav.openTerminal(null) })
                    }
                }
            }
        }
        Row(Modifier.weight(1f).fillMaxWidth()) {
            if (plan.left.isNotEmpty()) {
                Column(Modifier.width(320.dp).fillMaxHeight().testTag("shell.column.left")) {
                    plan.left.forEach { s ->
                        val m = if (s.id == "agents") Modifier.weight(1f) else Modifier.heightIn(max = 200.dp).verticalScroll(rememberScrollState())
                        Box(m.fillMaxWidth()) { ModuleView(ctx(s)) }
                        HorizontalDivider()
                    }
                }
                VerticalDivider()
            }
            Column(Modifier.weight(1f).fillMaxHeight().testTag("shell.column.center")) {
                if (plan.center.isEmpty()) {
                    Text("Turn on Tabs or Panes in Modules.", Modifier.padding(16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                plan.center.forEach { s ->
                    val m = if (s.id == "tabs") Modifier.heightIn(max = 140.dp) else Modifier.weight(1f)
                    Box(m.fillMaxWidth().verticalScroll(rememberScrollState())) { ModuleView(ctx(s)) }
                    HorizontalDivider()
                }
            }
            plan.side.firstOrNull { it.id == side }?.let { s ->
                VerticalDivider()
                Box(Modifier.width(300.dp).fillMaxHeight().verticalScroll(rememberScrollState()).testTag("shell.column.side")) { ModuleView(ctx(s)) }
            }
            if (showWork && !workSheet && plan.right.isNotEmpty()) {
                VerticalDivider()
                Box(Modifier.width(300.dp).fillMaxHeight().testTag("shell.column.right")) {
                    TabModules(host, hub, modules, subNav, agents, plan.right, Placement.Column, key = "work")
                }
            }
        }
    }
    if (showWork && workSheet && plan.right.isNotEmpty()) {
        androidx.compose.material3.ModalBottomSheet(onDismissRequest = { showWork = false },
            sheetState = androidx.compose.material3.rememberModalBottomSheetState(skipPartiallyExpanded = true),
            modifier = Modifier.testTag("shell.work.sheet")) {
            Box(Modifier.fillMaxWidth().fillMaxHeight(0.9f)) {
                TabModules(host, hub, modules, subNav, agents, plan.right, Placement.Column, key = "work")
            }
        }
    }
}
