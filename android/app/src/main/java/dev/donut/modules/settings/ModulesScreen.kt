package dev.donut.modules.settings

import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DragHandle
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.donut.AdaptiveTopBar
import dev.donut.BarAction
import dev.donut.modules.ModulesController
import dev.donut.modules.Warn
import dev.donut.modules.moduleIcon
import uniffi.donut_ffi.AuthState
import uniffi.donut_ffi.ModuleState
import uniffi.donut_ffi.ModuleStatus
import uniffi.donut_ffi.NotifierState
import uniffi.donut_ffi.SettingKind

/**
 * Settings → Modules (#71), the twin of ios/Donut/Modules/Settings/ModulesScreen.swift: every
 * module for this host in the person's order (long-press and drag the handle, or the row's Move
 * up / Move down accessibility actions), each with its switch, its settings, and, when the host
 * lacks what it needs, the hint (greyed) and Set up. Below: what the probe found, and Check again.
 */
@Composable
fun ModulesScreen(modules: ModulesController, onBack: () -> Unit, onSettings: (String) -> Unit, onSetup: (ModuleStatus) -> Unit) {
    val statuses by rememberUpdatedState(modules.statuses)
    var dragging by remember { mutableStateOf<String?>(null) }
    var dy by remember { mutableFloatStateOf(0f) }
    var rowHeight by remember { mutableIntStateOf(1) }
    Column(Modifier.fillMaxSize()) {
        AdaptiveTopBar(title = "Modules", navigation = BarAction("Back", "modules.back", onClick = onBack), actions = emptyList())
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).testTag("modules.list")) {
            Text("Choices are kept for this host. Long-press a module's handle and drag to change the order of tabs and columns. " +
                "A greyed module needs something this host doesn't have yet.",
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(16.dp))
            statuses.forEachIndexed { index, s ->
                key(s.id) {
                    val moveTo = { to: Int -> if (to in statuses.indices) modules.move(s.id, to) }
                    ModuleSettingRow(
                        s, modules,
                        modifier = Modifier
                            .onSizeChanged { rowHeight = it.height.coerceAtLeast(1) }
                            .graphicsLayer { translationY = if (dragging == s.id) dy else 0f }
                            .semantics {
                                customActions = listOf(
                                    CustomAccessibilityAction("Move up") { moveTo(index - 1); true },
                                    CustomAccessibilityAction("Move down") { moveTo(index + 1); true },
                                )
                            },
                        handle = Modifier.pointerInput(s.id) {
                            detectDragGesturesAfterLongPress(
                                onDragStart = { dragging = s.id; dy = 0f },
                                onDragEnd = { dragging = null; dy = 0f },
                                onDragCancel = { dragging = null; dy = 0f },
                                onDrag = { change, amount ->
                                    change.consume()
                                    dy += amount.y
                                    val at = statuses.indexOfFirst { it.id == s.id }
                                    if (dy > rowHeight / 2f && at < statuses.lastIndex) { modules.move(s.id, at + 1); dy -= rowHeight }
                                    else if (dy < -rowHeight / 2f && at > 0) { modules.move(s.id, at - 1); dy += rowHeight }
                                },
                            )
                        },
                        onSettings = { onSettings(s.id) },
                        onSetup = { onSetup(s) },
                    )
                }
                HorizontalDivider()
            }
            HostFactsSection(modules)
        }
    }
}

@Composable
private fun ModuleSettingRow(s: ModuleStatus, modules: ModulesController, modifier: Modifier, handle: Modifier,
                             onSettings: () -> Unit, onSetup: () -> Unit) {
    val spec = ModulesController.spec(s.id)
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val off = s.state == ModuleState.UNAVAILABLE
    Column(modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp).testTag("modules.row.${s.id}")) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Default.DragHandle, "Reorder ${s.title}", handle.size(32.dp).testTag("modules.handle.${s.id}"), tint = dim)
            Spacer(Modifier.width(8.dp))
            Icon(moduleIcon(s.id), null, tint = if (off) dim else MaterialTheme.colorScheme.onSurface)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(s.title, color = if (off) dim else MaterialTheme.colorScheme.onSurface)
                Text(spec?.summary ?: "", style = MaterialTheme.typography.bodySmall, color = dim)
            }
            Switch(checked = s.enabled, onCheckedChange = { modules.setEnabled(s.id, it) }, modifier = Modifier.testTag("modules.toggle.${s.id}"))
        }
        val hint = s.hint
        if (hint != null && (s.state == ModuleState.UNAVAILABLE || s.state == ModuleState.CHECKING)) {
            Text(hint, style = MaterialTheme.typography.bodySmall, color = if (off) Warn else dim,
                modifier = Modifier.padding(start = 40.dp, top = 4.dp).testTag("modules.hint.${s.id}"))
        }
        Row(Modifier.padding(start = 32.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            if (spec?.settings?.isNotEmpty() == true) {
                TextButton(onClick = onSettings, Modifier.testTag("modules.settings.${s.id}")) { Text("Settings") }
            }
            if (off && s.setupAction != null) {
                TextButton(onClick = onSetup, Modifier.testTag("modules.setup.${s.id}")) { Text("Set up") }
            }
        }
    }
}

/** One module's settings (main-plus's options for it) and its switch. */
@Composable
fun ModuleSettingsScreen(id: String, modules: ModulesController, onBack: () -> Unit) {
    val spec = ModulesController.spec(id)
    Column(Modifier.fillMaxSize()) {
        AdaptiveTopBar(title = spec?.title ?: id, navigation = BarAction("Back", "module-settings.back", onClick = onBack), actions = emptyList())
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("On", Modifier.weight(1f))
                Switch(checked = modules.status(id)?.enabled ?: false, onCheckedChange = { modules.setEnabled(id, it) },
                    modifier = Modifier.testTag("module-settings.enabled"))
            }
            spec?.settings?.forEach { set ->
                HorizontalDivider()
                Text(set.label, style = MaterialTheme.typography.titleSmall)
                val value = modules.value(id, set.key)
                when (set.kind) {
                    SettingKind.CHOICE -> set.choices.forEach { c ->
                        Row(Modifier.fillMaxWidth()
                            .selectable(selected = value == c.value, role = Role.RadioButton, onClick = { modules.setValue(id, set.key, c.value) })
                            .testTag("module-settings.${set.key}.${c.value}")
                            .padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            RadioButton(selected = value == c.value, onClick = null)
                            Spacer(Modifier.width(8.dp))
                            Text(c.label)
                        }
                    }
                    SettingKind.SWITCH -> Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(set.label, Modifier.weight(1f))
                        Switch(checked = value == "true", onCheckedChange = { modules.setValue(id, set.key, if (it) "true" else "false") },
                            modifier = Modifier.testTag("module-settings.${set.key}"))
                    }
                    SettingKind.LIST -> ListSettingField(set.key, set.label, value) { modules.setValue(id, set.key, it) }
                }
                Text(set.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

/** What the capability probe found on the host, and Check again. */
@Composable
private fun HostFactsSection(modules: ModulesController) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text("This host", style = MaterialTheme.typography.titleSmall)
        val f = modules.facts
        if (f == null) {
            Text(if (modules.probing) "Checking…" else "Not checked yet: connect to the host.", color = dim)
        } else {
            fun installed(b: Boolean?) = b?.let { if (it) "installed" else "not installed" }
            fun auth(tool: Boolean?, a: AuthState?) = tool?.let { t ->
                if (!t) "not installed" else when (a) {
                    AuthState.OK -> "signed in"; AuthState.LOGGED_OUT -> "not signed in"; AuthState.KEYCHAIN_LOCKED -> "keychain locked"; null -> "installed"
                }
            }
            Fact("System", f.os?.let { os -> f.packageManager?.let { "$os · $it" } ?: os }, "os")
            Fact("herdr (hc)", f.hc?.let { if (it) f.hcVersion ?: "installed" else "not installed" }, "hc")
            Fact("herdr-app layout", f.herdrAppDoc?.let { if (it) "yes" else "no" }, "herdr-app")
            Fact("git", installed(f.git), "git")
            Fact("GitHub CLI", auth(f.gh, f.ghAuth), "gh")
            Fact("twg", auth(f.twg, f.twgAuth), "twg")
            Fact("cswap", installed(f.cswap), "cswap")
            Fact("Claude Code", installed(f.claude), "claude")
            Fact("Notifier", f.notifier?.let {
                when (it) { NotifierState.RUNNING -> "running"; NotifierState.INSTALLED -> "installed, not running"; NotifierState.MISSING -> "not installed" }
            }, "notifier")
            if (!f.complete) Text("The last check was cut short; what it didn't reach shows as unknown.", style = MaterialTheme.typography.bodySmall, color = dim)
            val ago = (System.currentTimeMillis() - f.probedAtMs.toLong()).coerceAtLeast(0) / 60_000
            Text(if (ago < 1) "Checked just now." else "Checked $ago min ago.", style = MaterialTheme.typography.bodySmall, color = dim)
        }
        modules.probeProblem?.let { Text(it, color = Warn, style = MaterialTheme.typography.bodySmall) }
        Row(verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = { modules.reprobe() }, enabled = !modules.probing, modifier = Modifier.testTag("modules.reprobe")) { Text("Check again") }
            if (modules.probing) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
        }
    }
}

@Composable
private fun Fact(label: String, value: String?, key: String) {
    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}.testTag("modules.fact.$key")) {
        Text(label, Modifier.weight(1f))
        Text(value ?: "unknown", color = if (value == null) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface)
    }
}

/**
 * A list setting (watched repos, project keys): names separated by commas, saved on Done or when
 * the field loses focus. The core checks every item; a list it refuses stays, marked, until fixed.
 */
@Composable
private fun ListSettingField(key: String, label: String, value: String, save: (String) -> Boolean) {
    var text by remember(value) { mutableStateOf(value) }
    var refused by remember { mutableStateOf(false) }
    fun commit() { if (text != value) refused = !save(text) }
    OutlinedTextField(
        value = text,
        onValueChange = { text = it; refused = false },
        label = { Text(label) },
        isError = refused,
        supportingText = if (refused) ({ Text("Something in this list isn't a name donut accepts.") }) else null,
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { commit() }),
        modifier = Modifier.fillMaxWidth().onFocusChanged { if (!it.isFocused) commit() }.testTag("module-settings.$key"),
    )
}
