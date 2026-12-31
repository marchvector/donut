import SwiftUI

/// GitHub (#71 placeholder): pull requests and issues through the host's `gh` (GraphQL), per
/// `show`. Tokens never leave the host. The GitHub slice replaces this file.
struct WorkGithubModule: View {
    let ctx: ModuleContext

    var body: some View {
        ModulePlaceholder(ctx: ctx, detail: "Pull requests and issues (showing: \(ctx.setting("show"))).")
    }
}
