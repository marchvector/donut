package dev.donut.modules.panes

import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder

/**
 * Panes (#71 placeholder): the selected tab's terminals in their row/column split tree, or one at
 * a time (`layout`). Focus and zoom are phone-local. The Panes slice replaces this file.
 */
@Composable
fun PanesModule(ctx: ModuleContext) {
    ModulePlaceholder(ctx, "The selected tab's terminals (layout: ${ctx.setting("layout")}).") {
        TextButton(onClick = { ctx.nav.openTerminal(null) }, Modifier.testTag("module.panes.shell")) { Text("Shell") }
    }
}
