import SwiftUI

/// Jira (#71 placeholder): your issues or the sprint through the host's `twg` (in a login
/// shell), per `scope`. The Jira slice replaces this file.
struct WorkJiraModule: View {
    let ctx: ModuleContext

    var body: some View {
        ModulePlaceholder(ctx: ctx, detail: "Your Jira issues or the sprint (showing: \(ctx.setting("scope"))).")
    }
}
