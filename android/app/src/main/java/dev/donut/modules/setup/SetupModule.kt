package dev.donut.modules.setup

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Error
import androidx.compose.material.icons.filled.RadioButtonUnchecked
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.donut.modules.ModuleContext
import dev.donut.modules.Warn
import uniffi.donut_ffi.SetupInputKind
import uniffi.donut_ffi.setupSuggestions

/**
 * Host setup (#78), the twin of ios/Donut/Modules/Setup/SetupModule.swift: what this host is
 * missing for the modules that are on (and the notifier, for push), each with a guided setup
 * action. Opened with [action] (a module's Set up) it goes straight to that action's flow. Every
 * command is shown exactly before it runs; sudo asks twice; output streams in; then the host is
 * checked again. Only offered on a full-shell key: a host that never answered the probe gets an
 * explanation instead.
 */
@Composable
fun SetupModule(ctx: ModuleContext, action: String? = null) {
    var open by rememberSaveable(action) { mutableStateOf(action) }
    val current = open
    if (current != null) {
        SetupFlow(ctx, current, onBack = if (action == null) ({ open = null }) else null, onOpen = { open = it })
    } else {
        SetupList(ctx) { open = it }
    }
}

@Composable
private fun SetupList(ctx: ModuleContext, onOpen: (String) -> Unit) {
    val modules = ctx.modules
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val suggestions = setupSuggestions(modules.statuses, modules.facts)
    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text("Host setup", style = MaterialTheme.typography.titleMedium)
        if (modules.facts == null) {
            Text(if (modules.probing) "Checking the host…" else "Guided setup needs a full-shell key and a host check: connect to the host first.",
                color = dim, modifier = Modifier.testTag("setup.not-offered"))
        } else if (suggestions.isEmpty()) {
            Text("Nothing to set up: every module that's on has what it needs.", modifier = Modifier.testTag("setup.nothing"))
        }
        suggestions.forEach { s ->
            Column(Modifier.fillMaxWidth().clickable { onOpen(s.action) }.padding(vertical = 6.dp).testTag("setup.suggestion.${s.action}")) {
                Text(s.title, fontWeight = FontWeight.SemiBold)
                Text(s.reason, style = MaterialTheme.typography.bodySmall, color = dim)
                if (s.modules.isNotEmpty()) {
                    Text("For " + s.modules.mapNotNull { dev.donut.modules.ModulesController.spec(it)?.title }.joinToString(", "),
                        style = MaterialTheme.typography.labelSmall, color = dim)
                }
            }
        }
        TextButton(onClick = { modules.reprobe() }, enabled = !modules.probing, modifier = Modifier.testTag("setup.recheck")) {
            Text(if (modules.probing) "Checking…" else "Check again")
        }
    }
}

@Composable
private fun SetupFlow(ctx: ModuleContext, action: String, onBack: (() -> Unit)?, onOpen: (String) -> Unit) {
    val modules = ctx.modules
    val run = remember(action) { SetupRun(action, modules.facts) }
    val scope = rememberCoroutineScope()
    var confirming by remember { mutableStateOf(false) }
    var confirmingSudo by remember { mutableStateOf(false) }
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val clipboard = LocalClipboardManager.current
    val uri = LocalUriHandler.current
    val plan = run.plan
    DisposableEffect(run) { onDispose { run.cancel(); run.clearSecrets() } }

    fun start() {
        val ssh = modules.session ?: return
        run.start(scope, ssh, modules)
    }

    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (onBack != null) TextButton(onClick = onBack, enabled = !run.isRunning, modifier = Modifier.testTag("setup.back")) { Text("‹ Host setup") }
        Text("Action: $action", fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelSmall, color = dim,
            modifier = Modifier.testTag("module.setup.action"))
        Text(plan.title, style = MaterialTheme.typography.titleLarge, modifier = Modifier.testTag("setup.flow.title"))
        val unsupported = plan.unsupported
        if (unsupported != null) {
            Text(unsupported, modifier = Modifier.testTag("setup.unsupported"))
            return@Column
        }
        Text(plan.summary, style = MaterialTheme.typography.bodyMedium, color = dim)

        // Inputs: checked by the core; the token is hidden and never saved.
        plan.inputs.forEach { i ->
            val secret = i.kind == SetupInputKind.SECRET
            OutlinedTextField(
                value = run.values[i.key] ?: "",
                onValueChange = { run.values[i.key] = it },
                label = { Text(i.label + if (i.required) "" else " (optional)") },
                placeholder = { Text(i.help) },
                singleLine = true,
                enabled = !run.isRunning,
                textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
                keyboardOptions = KeyboardOptions(keyboardType = when (i.kind) {
                    SetupInputKind.SECRET -> KeyboardType.Password
                    SetupInputKind.EMAIL -> KeyboardType.Email
                    else -> KeyboardType.Uri
                }),
                supportingText = {
                    val p = run.inputProblem?.takeIf { it.first == i.key }
                    if (p != null) Text("${i.label}: ${p.second}", color = Warn, modifier = Modifier.testTag("setup.input.${i.key}.problem"))
                    else Text(i.help)
                },
                modifier = Modifier.fillMaxWidth().testTag("setup.input.${i.key}"),
            )
        }

        // The steps: exactly what is sent.
        plan.steps.forEachIndexed { n, s ->
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    val r = run.results[n]
                    when {
                        r != null -> Icon(if (r.ok) Icons.Default.CheckCircle else Icons.Default.Error, null, Modifier.size(18.dp),
                            tint = if (r.ok) Color(0xFF66BB6A) else Color(0xFFEF5350))
                        run.phase == SetupRun.Phase.Running(n) -> CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                        else -> Icon(Icons.Default.RadioButtonUnchecked, null, Modifier.size(18.dp), tint = dim)
                    }
                    Text("${n + 1}. ${s.title}", fontWeight = FontWeight.SemiBold)
                    if (s.sudo) {
                        Text("sudo", style = MaterialTheme.typography.labelSmall, fontWeight = FontWeight.Bold,
                            modifier = Modifier.background(Warn.copy(alpha = 0.3f), RoundedCornerShape(50)).padding(horizontal = 6.dp, vertical = 1.dp)
                                .testTag("setup.step.$n.sudo"))
                    }
                }
                SelectionContainer {
                    Text(s.command, fontFamily = FontFamily.Monospace, fontSize = 12.sp,
                        modifier = Modifier.fillMaxWidth().background(dim.copy(alpha = 0.12f), RoundedCornerShape(6.dp)).padding(8.dp)
                            .testTag("setup.step.$n.command"))
                }
                if (s.stdinInputs.isNotEmpty()) {
                    val names = s.stdinInputs.mapNotNull { k -> plan.inputs.firstOrNull { it.key == k }?.label }
                    Text("Sent on stdin, not in the command: " + names.joinToString(", "), style = MaterialTheme.typography.labelSmall, color = dim)
                }
            }
        }

        // Run / Stop.
        val connected = modules.session?.let { !it.isClosed() } ?: false
        when {
            run.phase is SetupRun.Phase.Running ->
                OutlinedButton(onClick = { run.cancel() }, modifier = Modifier.testTag("setup.cancel")) { Text("Stop") }
            run.phase != SetupRun.Phase.Rechecking ->
                Button(onClick = { if (run.checkInputs()) confirming = true }, enabled = connected, modifier = Modifier.testTag("setup.run")) {
                    Text(if (run.phase == SetupRun.Phase.Editing) "Run" else "Run again")
                }
        }
        if (!connected) Text("Not connected to the host.", style = MaterialTheme.typography.bodySmall, color = dim)

        // The device code.
        run.deviceCode?.let { code ->
            Column(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.primary.copy(alpha = 0.12f), RoundedCornerShape(10.dp)).padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Enter this code at github.com/login/device")
                Text(code, fontFamily = FontFamily.Monospace, fontWeight = FontWeight.Bold, fontSize = 32.sp, modifier = Modifier.testTag("setup.devicecode"))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { clipboard.setText(AnnotatedString(code)) }) { Text("Copy") }
                    OutlinedButton(onClick = { uri.openUri(SetupRun.DEVICE_URL) }, modifier = Modifier.testTag("setup.devicecode.open")) { Text("Open GitHub") }
                }
            }
        }

        // The output, as the core cleaned it.
        if (run.lines.isNotEmpty()) {
            val scroll = rememberScrollState()
            LaunchedEffect(run.lines.size) { scroll.animateScrollTo(scroll.maxValue) }
            SelectionContainer {
                Column(Modifier.fillMaxWidth().heightIn(max = 260.dp).background(Color.Black.copy(alpha = 0.35f), RoundedCornerShape(6.dp))
                    .verticalScroll(scroll).padding(8.dp).semantics(mergeDescendants = true) {}.testTag("setup.output")) {
                    run.lines.forEach { Text(it.ifEmpty { " " }, fontFamily = FontFamily.Monospace, fontSize = 12.sp) }
                }
            }
        }

        // The result and the re-check.
        when (val p = run.phase) {
            SetupRun.Phase.Rechecking -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.testTag("setup.rechecking")) {
                CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp); Text("Checking the host again…")
            }
            is SetupRun.Phase.Finished -> {
                val next = setupSuggestions(modules.statuses, modules.facts)
                if (p.ok) {
                    Text("Done.", color = Color(0xFF66BB6A), modifier = Modifier.testTag("setup.result.ok"))
                    if (next.any { it.action == action }) Text("The host check still asks for this; see the output above.", style = MaterialTheme.typography.bodySmall, color = dim)
                } else {
                    Text(run.problem ?: "It didn't finish.", color = Warn, modifier = Modifier.testTag("setup.result.failed"))
                    val sudoCmd = plan.steps.firstOrNull { it.sudo }?.command
                    if (run.sudoWantsPassword && sudoCmd != null) {
                        OutlinedButton(onClick = { clipboard.setText(AnnotatedString(sudoCmd)) }, modifier = Modifier.testTag("setup.sudo.copy")) { Text("Copy the command") }
                    }
                }
                next.filter { it.action != action }.forEach { n ->
                    TextButton(onClick = { onOpen(n.action) }, modifier = Modifier.testTag("setup.next.${n.action}")) { Text("Next: ${n.title}") }
                }
            }
            else -> {}
        }
    }

    if (confirming) {
        AlertDialog(
            onDismissRequest = { confirming = false },
            title = { Text("Run on ${ctx.host.name}?") },
            text = {
                Text(plan.steps.joinToString("\n\n") { it.command }, fontFamily = FontFamily.Monospace, fontSize = 11.sp,
                    modifier = Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState()).testTag("setup.confirm.commands"))
            },
            confirmButton = {
                TextButton(onClick = {
                    confirming = false
                    if (plan.needsSudo) confirmingSudo = true else start()
                }, modifier = Modifier.testTag("setup.confirm.run")) { Text("Run") }
            },
            dismissButton = { TextButton(onClick = { confirming = false }) { Text("Cancel") } },
        )
    }
    if (confirmingSudo) {
        AlertDialog(
            onDismissRequest = { confirmingSudo = false },
            title = { Text("This uses sudo") },
            text = { Text("It runs as root on ${ctx.host.name} (sudo -n). donut never asks for or sends your password: if sudo wants one, run the command in the host's Shell instead.") },
            confirmButton = {
                TextButton(onClick = { confirmingSudo = false; start() }, modifier = Modifier.testTag("setup.confirm.sudo")) { Text("Run with sudo", color = Warn) }
            },
            dismissButton = { TextButton(onClick = { confirmingSudo = false }) { Text("Cancel") } },
        )
    }
}
