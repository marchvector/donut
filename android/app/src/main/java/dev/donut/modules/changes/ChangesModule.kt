package dev.donut.modules.changes

import androidx.compose.runtime.Composable
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder

/**
 * Changes (#71 placeholder): git changes in the selected space's folder, beside the pane on large
 * screens (`side_panel`). The Changes slice replaces this file.
 */
@Composable
fun ChangesModule(ctx: ModuleContext) {
    ModulePlaceholder(ctx, "The git changes in the selected space's folder.")
}
