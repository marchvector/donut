package dev.donut.modules.workgithub

import androidx.compose.runtime.Composable
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder

/**
 * GitHub (#71 placeholder): pull requests and issues through the host's `gh` (GraphQL), per
 * `show`. Tokens never leave the host. The GitHub slice replaces this file.
 */
@Composable
fun WorkGithubModule(ctx: ModuleContext) {
    ModulePlaceholder(ctx, "Pull requests and issues (showing: ${ctx.setting("show")}).")
}
