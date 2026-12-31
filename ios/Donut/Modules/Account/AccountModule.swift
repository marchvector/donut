import SwiftUI

/// Account (#71 placeholder): the Claude account card from `cswap list --json`, for the selected
/// session or this host (`account_card`). The Account slice replaces this file.
struct AccountModule: View {
    let ctx: ModuleContext

    var body: some View {
        ModulePlaceholder(ctx: ctx, detail: "The Claude account card (showing: \(ctx.setting("account_card"))).")
    }
}
