import SwiftUI

/// Hardware-keyboard shortcuts. SwiftUI turns these into UIKeyCommands, so holding ⌘ on an iPad
/// lists them in the discoverability overlay (and the menu bar on iPadOS 26). They act on the
/// focused window only.
struct DonutCommands: Commands {
    @FocusedValue(\.donutWindow) private var window

    var body: some Commands {
        SidebarCommands()
        CommandMenu("Session") {
            Button("New Shell") { window?.newShell() }
                .keyboardShortcut("t", modifiers: .command)
            Button("Close Session") { window?.closeSession() }
                .keyboardShortcut("w", modifiers: .command)
            Divider()
            Button("Next Session") { window?.cycleSession(1) }
                .keyboardShortcut("]", modifiers: [.command, .shift])
            Button("Previous Session") { window?.cycleSession(-1) }
                .keyboardShortcut("[", modifiers: [.command, .shift])
            Divider()
            ForEach(1...9, id: \.self) { n in
                Button("Session \(n)") { window?.selectSession(n) }
                    .keyboardShortcut(KeyEquivalent(Character("\(n)")), modifiers: .command)
            }
            Divider()
            Button("Command Palette…") { window?.openPalette() }
                .keyboardShortcut("k", modifiers: .command)
        }
    }
}
