import SwiftUI

/// Files (#71 placeholder): the selected space's folder over SFTP, beside the pane on large
/// screens (`side_panel`). Until the Files slice replaces this file it opens the existing browser.
struct FilesModule: View {
    let ctx: ModuleContext

    var body: some View {
        ModulePlaceholder(ctx: ctx, detail: "The selected space's folder.") {
            NavigationLink { FilesRoot(host: ctx.host) } label: { Label("Open the file browser", systemImage: "folder") }
                .accessibilityIdentifier("module.files.browser")
        }
    }
}
