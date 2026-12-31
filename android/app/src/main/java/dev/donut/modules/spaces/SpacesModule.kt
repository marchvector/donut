package dev.donut.modules.spaces

import androidx.compose.runtime.Composable
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulePlaceholder

/**
 * Spaces (#71 placeholder): herdr-app's spaces from the host's `herdr-app` doc (`doc.get`, live
 * through `events.subscribe {docs}`), each with its folder and, per `space_tabs`, its tabs.
 * Read-only: the phone never changes the layout. The Spaces slice replaces this file.
 */
@Composable
fun SpacesModule(ctx: ModuleContext) {
    ModulePlaceholder(ctx, "herdr-app's spaces, each with its folder and tabs (tabs in the list: ${ctx.setting("space_tabs")}).")
}
