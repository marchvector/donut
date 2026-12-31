package dev.donut.modules.account

import androidx.compose.runtime.Composable
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder

/**
 * Account (#71 placeholder): the Claude account card from `cswap list --json`, for the selected
 * session or this host (`account_card`). The Account slice replaces this file.
 */
@Composable
fun AccountModule(ctx: ModuleContext) {
    ModulePlaceholder(ctx, "The Claude account card (showing: ${ctx.setting("account_card")}).")
}
