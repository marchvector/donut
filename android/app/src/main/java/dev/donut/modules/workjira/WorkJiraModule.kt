package dev.donut.modules.workjira

import androidx.compose.runtime.Composable
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder

/**
 * Jira (#71 placeholder): your issues or the sprint through the host's `twg` (in a login shell),
 * per `scope`. The Jira slice replaces this file.
 */
@Composable
fun WorkJiraModule(ctx: ModuleContext) {
    ModulePlaceholder(ctx, "Your Jira issues or the sprint (showing: ${ctx.setting("scope")}).")
}
