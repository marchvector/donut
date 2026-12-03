import SwiftUI

/// The row above the keyboard: Esc, sticky Ctrl/Alt, Tab, arrows and the symbols iOS hides.
struct KeyBar: View {
    let controller: TerminalController
    private let symbols = ["|", "~", "/", "-", "_", "`", "{", "}", "[", "]", "<", ">", "$", "&"]

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                Button { controller.composing = true } label: {
                    Image(systemName: "mic.fill").frame(minWidth: 34, minHeight: 34)
                        .background(RoundedRectangle(cornerRadius: 6).fill(Theme.accent.opacity(0.25)))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Compose or dictate")
                .accessibilityIdentifier("keybar.compose")
                key("esc") { controller.key(.escape) }
                modifier("ctrl", controller.mods.ctrl) { controller.mods.tapCtrl() }
                modifier("alt", controller.mods.alt) { controller.mods.tapAlt() }
                key("tab") { controller.key(.tab) }
                key("↑") { controller.key(.up) }
                key("↓") { controller.key(.down) }
                key("←") { controller.key(.left) }
                key("→") { controller.key(.right) }
                key("^C") { controller.ctrlC() }
                ForEach(symbols, id: \.self) { s in key(s) { controller.type(s) } }
                key("paste") { if let s = UIPasteboard.general.string { controller.paste(s) } }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
        }
        .background(.bar)
    }

    private func key(_ label: String, action: @escaping () -> Void) -> some View {
        Button(action: {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        }) {
            Text(label).font(.system(.callout, design: .monospaced))
                .frame(minWidth: 34, minHeight: 34)
                .padding(.horizontal, 4)
                .background(RoundedRectangle(cornerRadius: 6).fill(Color(.tertiarySystemFill)))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("key.\(label)")
    }

    private func modifier(_ label: String, _ state: StickyMods.State, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(label).font(.system(.callout, design: .monospaced))
                .frame(minWidth: 40, minHeight: 34)
                .foregroundStyle(state == .off ? Color.primary : Color.black)
                .background(RoundedRectangle(cornerRadius: 6).fill(
                    state == .off ? Color(.tertiarySystemFill) : (state == .locked ? Theme.accent : Theme.accent.opacity(0.6))))
        }
        .buttonStyle(.plain)
    }
}
