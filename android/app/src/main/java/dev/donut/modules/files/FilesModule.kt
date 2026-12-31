package dev.donut.modules.files

import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder

/**
 * Files (#71 placeholder): the selected space's folder over SFTP, beside the pane on large
 * screens (`side_panel`). Until the Files slice replaces this file it opens the existing browser.
 */
@Composable
fun FilesModule(ctx: ModuleContext) {
    ModulePlaceholder(ctx, "The selected space's folder.") {
        TextButton(onClick = ctx.nav.openFiles, Modifier.testTag("module.files.browser")) { Text("Open the file browser") }
    }
}
