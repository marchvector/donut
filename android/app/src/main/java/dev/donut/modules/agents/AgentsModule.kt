package dev.donut.modules.agents

import androidx.compose.runtime.Composable
import dev.donut.modules.ModuleContext

/**
 * Agents (#71): until the Agents slice replaces this file, the host's existing screen (Needs
 * you, agents, start agent, layouts, focus, shell, files, forwards), so nothing it reached is
 * lost. It explains itself when the host has no hc.
 */
@Composable
fun AgentsModule(ctx: ModuleContext) {
    ctx.agents()
}
