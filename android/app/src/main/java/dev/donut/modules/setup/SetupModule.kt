package dev.donut.modules.setup

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder
import uniffi.donut_ffi.ModuleState

/**
 * Host setup (#71 placeholder): what this host is missing for the modules that are on, and the
 * setup actions that would add it (`ModuleStatus.setupAction`: install-hc, gh-login,
 * unlock-keychain, …). Running them is the Setup slice; it replaces this file. [action] is the one
 * a Set up button asked for.
 */
@Composable
fun SetupModule(ctx: ModuleContext, action: String? = null) {
    val missing = ctx.modules.statuses.filter { it.state == ModuleState.UNAVAILABLE }
    ModulePlaceholder(ctx, "Setting a host up from the phone arrives in a later slice.") {
        if (action != null) {
            Text("Action: $action", fontFamily = FontFamily.Monospace, modifier = Modifier.testTag("module.setup.action"))
        }
        missing.forEach { s ->
            Column(Modifier.semantics(mergeDescendants = true) {}.testTag("module.setup.missing.${s.id}")) {
                Text(s.title, style = MaterialTheme.typography.bodyMedium)
                s.hint?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                s.setupAction?.let { Text(it, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall) }
            }
        }
    }
}
