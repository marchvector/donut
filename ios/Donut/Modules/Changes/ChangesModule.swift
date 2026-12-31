import SwiftUI

/// Changes (#71 placeholder): git changes in the selected space's folder, beside the pane on
/// large screens (`side_panel`). The Changes slice replaces this file.
struct ChangesModule: View {
    let ctx: ModuleContext

    var body: some View {
        ModulePlaceholder(ctx: ctx, detail: "The git changes in the selected space's folder.")
    }
}
