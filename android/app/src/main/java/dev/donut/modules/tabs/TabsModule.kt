package dev.donut.modules.tabs

import androidx.compose.runtime.Composable
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder

/**
 * Tabs (#71 placeholder): the selected space's tabs as herdr-app's tab strip, with a split tab's
 * panes under it when `split_panes` is on. Selecting a tab is phone-local; tabs are never renamed,
 * moved or closed from here. The Tabs slice replaces this file.
 */
@Composable
fun TabsModule(ctx: ModuleContext) {
    ModulePlaceholder(ctx, "The selected space's tabs (split panes listed: ${ctx.setting("split_panes")}).")
}
