import SwiftUI

/// Panes (#71 placeholder): the selected tab's terminals in their row/column split tree, or one
/// at a time (`layout`). Focus and zoom are phone-local. The Panes slice replaces this file.
struct PanesModule: View {
    let ctx: ModuleContext

    var body: some View {
        ModulePlaceholder(ctx: ctx, detail: "The selected tab's terminals (layout: \(ctx.setting("layout"))).") {
            NavigationLink { TerminalScreen(host: ctx.host, command: nil) } label: { Label("Shell", systemImage: "terminal") }
                .accessibilityIdentifier("module.panes.shell")
        }
    }
}
