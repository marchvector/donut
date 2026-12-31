import SwiftUI

/// Tabs (#71 placeholder): the selected space's tabs as herdr-app's tab strip, with a split
/// tab's panes under it when `split_panes` is on. Selecting a tab is phone-local; tabs are never
/// renamed, moved or closed from here. The Tabs slice replaces this file.
struct TabsModule: View {
    let ctx: ModuleContext

    var body: some View {
        ModulePlaceholder(ctx: ctx, detail: "The selected space's tabs (split panes listed: \(ctx.setting("split_panes"))).")
    }
}
