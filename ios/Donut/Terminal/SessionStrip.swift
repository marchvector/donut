import SwiftUI

/// Chips for every open session; tap to switch, long-press to close.
struct SessionStrip: View {
    @Environment(SessionStore.self) private var sessions
    @Binding var currentId: String?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    ForEach(sessions.sessions) { s in
                        Button { currentId = s.id } label: {
                            HStack(spacing: 5) {
                                Circle().fill(dot(s.controller)).frame(width: 7, height: 7)
                                // Our host name first: the remote title can't impersonate another machine.
                                Text("\(s.hostName) · \(String(s.label.prefix(40)))").lineLimit(1)
                                    .font(.caption.weight(s.id == currentId ? .semibold : .regular))
                            }
                            .padding(.horizontal, 10).padding(.vertical, 6)
                            .background(s.id == currentId ? Theme.accent.opacity(0.3) : Color(.tertiarySystemFill), in: .capsule)
                        }
                        .buttonStyle(.plain)
                        .id(s.id)
                        .contextMenu {
                            Text(s.hostName)
                            Button("Close", systemImage: "xmark", role: .destructive) {
                                if currentId == s.id { currentId = sessions.sessions.first { $0.id != s.id }?.id }
                                sessions.close(s.id)
                            }
                        }
                        .accessibilityLabel("\(s.label) on \(s.hostName)")
                    }
                }
                .padding(.horizontal, 10).padding(.vertical, 6)
            }
            .onChange(of: currentId) { _, id in if let id { withAnimation { proxy.scrollTo(id, anchor: .center) } } }
        }
    }

    private func dot(_ c: TerminalController) -> Color {
        switch c.phase {
        case .live: c.staleSeconds == nil ? .green : .orange
        case .connecting, .idle: .yellow
        default: .gray
        }
    }
}

/// All open sessions, from anywhere (hosts list toolbar).
struct SessionsSheet: View {
    @Environment(SessionStore.self) private var sessions
    @Environment(HostStore.self) private var hosts
    @Environment(\.dismiss) private var dismiss
    let open: (SessionStore.Session) -> Void

    var body: some View {
        NavigationStack {
            List {
                if sessions.sessions.isEmpty { Text("No open sessions").foregroundStyle(Theme.dim) }
                ForEach(sessions.sessions) { s in
                    Button { dismiss(); open(s) } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(s.label)
                            Text(s.hostName + (s.controller.isMosh ? " · mosh" : " · ssh")).font(.caption).foregroundStyle(Theme.dim)
                        }
                    }
                }
                .onDelete { idx in idx.map { sessions.sessions[$0].id }.forEach(sessions.close) }
            }
            .navigationTitle("Sessions")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }
}
