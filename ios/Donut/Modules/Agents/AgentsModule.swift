import SwiftUI

/// Agents (#71): until the Agents slice replaces this file, the host's existing screen (Needs
/// you, agents, start agent, layouts, focus, shell, files, forwards), so nothing it reached is
/// lost. It explains itself when the host has no hc.
struct AgentsModule: View {
    let ctx: ModuleContext

    var body: some View {
        HostScreen(host: ctx.host)
    }
}
