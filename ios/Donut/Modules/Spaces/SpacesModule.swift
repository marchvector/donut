import SwiftUI

/// Spaces (#71 placeholder): herdr-app's spaces from the host's `herdr-app` doc (`doc.get`, live
/// through `events.subscribe {docs}`), each with its folder and, per the `space_tabs` setting, its
/// tabs. Read-only: the phone never changes the layout. The Spaces slice replaces this file.
struct SpacesModule: View {
    let ctx: ModuleContext

    var body: some View {
        ModulePlaceholder(ctx: ctx, detail: "herdr-app's spaces, each with its folder and tabs (tabs in the list: \(ctx.setting("space_tabs"))).")
    }
}
