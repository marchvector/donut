import SwiftUI

/// ⌘K: type to jump to a host, session or agent, or run an action. Ranking is the core's
/// `paletteRank`; agent names come from the host and are shown as plain text only.
struct CommandPalette: View {
    @Environment(WindowModel.self) private var window
    @Environment(HostStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openWindow) private var openWindow
    @State private var query = ""
    @State private var highlighted = 0
    @FocusState private var focused: Bool

    struct Item: Identifiable {
        let id: String
        let title: String
        let subtitle: String
        let icon: String
        let run: () -> Void
    }

    var body: some View {
        let items = items()
        let ranked = paletteRank(query: query, entries: items.map { PaletteEntry(title: $0.title, subtitle: $0.subtitle) })
            .compactMap { Int(exactly: $0) }.filter { $0 < items.count }.map { items[$0] }
        NavigationStack {
            let top = min(ranked.count, 50)
            List {
                TextField("Hosts, sessions, agents, actions", text: $query)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                    .focused($focused)
                    .onSubmit { if ranked.indices.contains(highlighted) { pick(ranked[highlighted]) } }
                    .onKeyPress(.downArrow) { highlighted = min(highlighted + 1, max(top - 1, 0)); return .handled }
                    .onKeyPress(.upArrow) { highlighted = max(highlighted - 1, 0); return .handled }
                    .accessibilityIdentifier("palette.query")
                ForEach(Array(ranked.prefix(50).enumerated()), id: \.element.id) { i, item in
                    Button { pick(item) } label: {
                        Label {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(verbatim: item.title).lineLimit(1)
                                Text(verbatim: item.subtitle).font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
                            }
                        } icon: { Image(systemName: item.icon) }
                    }
                    .listRowBackground(i == highlighted ? Theme.accent.opacity(0.25) : nil)
                    .accessibilityIdentifier("palette.item.\(i)")
                }
                if ranked.isEmpty { Text("Nothing matches").foregroundStyle(Theme.dim) }
            }
            .onChange(of: query) { highlighted = 0 }
            .navigationTitle("Go to…")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction) } }
            .onAppear { focused = true }
        }
        .presentationDetents([.medium, .large])
    }

    private func pick(_ item: Item) {
        dismiss()
        item.run()
    }

    private func items() -> [Item] {
        var out: [Item] = []
        for (i, s) in window.sessions.sessions.enumerated() {
            out.append(Item(id: "s:\(s.id)", title: "Switch to \(String(s.label.prefix(80)))",
                            subtitle: s.hostName + (i < 9 ? " · ⌘\(i + 1)" : ""), icon: "terminal") { [window] in window.show(s) })
        }
        for h in store.hosts {
            let id = h.id
            out.append(Item(id: "h:\(id)", title: "Open \(h.name)", subtitle: h.subtitle, icon: "server.rack") { [window] in window.go([.host(id)]) })
            out.append(Item(id: "n:\(id)", title: "New shell on \(h.name)", subtitle: h.subtitle + " · ⌘T", icon: "plus.rectangle") { [window] in window.newShell(on: id) })
            out.append(Item(id: "f:\(id)", title: "Files on \(h.name)", subtitle: h.subtitle, icon: "folder") { [window] in window.go([.host(id), .files(id)]) })
            out.append(Item(id: "p:\(id)", title: "Port forwards on \(h.name)", subtitle: h.subtitle, icon: "point.3.connected.trianglepath.dotted") { [window] in window.go([.host(id), .forwards(id)]) })
            if let hub = window.connections.existingHub(id), hub.phase == .live {
                out.append(Item(id: "c:\(id)", title: "Company on \(h.name)", subtitle: h.subtitle, icon: "building.2") { [window] in window.go([.host(id), .company(id)]) })
                for a in hub.agents where isValidAddress(address: a.address) {
                    let address = a.address
                    let name = String(a.name.prefix(80))
                    out.append(Item(id: "a:\(id):\(address)", title: "Attach \(name)", subtitle: "\(h.name) · \(address) · \(a.state)", icon: "person.crop.rectangle") { [window] in
                        window.go([.host(id), .terminal(id, command: attachCommand(address: address))])
                    })
                    if a.hasTranscript {
                        out.append(Item(id: "m:\(id):\(address)", title: "Chat with \(name)", subtitle: "\(h.name) · \(address)", icon: "bubble.left.and.bubble.right") { [window] in
                            window.go([.host(id), .chat(id, address: address)])
                        })
                    }
                }
            }
        }
        if UIApplication.shared.supportsMultipleScenes {
            out.append(Item(id: "w", title: "New window", subtitle: "Stage Manager / Split View", icon: "macwindow.badge.plus") { [openWindow] in openWindow(id: DonutWindowID.main) })
            if let id = window.currentHostId, let h = store.hosts.first(where: { $0.id == id }) {
                out.append(Item(id: "wh:\(id)", title: "Open \(h.name) in new window", subtitle: h.subtitle, icon: "macwindow.on.rectangle") { [openWindow] in openWindow(id: DonutWindowID.host, value: id) })
            }
        }
        return out
    }
}

/// Window group ids (`openWindow(id:)`).
enum DonutWindowID {
    static let main = "main"
    static let host = "host"
}
