import SwiftUI

/// A host's home: herdr agents (Needs you first) when hc is there, plus a plain shell.
struct HostScreen: View {
    @Environment(HostStore.self) private var store
    @Environment(HostConnections.self) private var connections
    let host: Host
    @State private var hub: HubController?
    /// The stored copy (picks up a pin trusted on this screen).
    private var current: Host { store.hosts.first { $0.id == host.id } ?? host }
    @State private var peeking: AgentRow?
    @State private var peekText = ""
    @State private var chatting: AgentRow?
    @State private var startingAgent = false
    @State private var launched: StartedAgent?
    /// Started from the sheet; opened in a tab once the sheet is gone (a push mid-dismiss is lost).
    @State private var justStarted: StartedAgent?

    var body: some View {
        List {
            if let hub {
                switch hub.phase {
                case .connecting:
                    HStack { ProgressView(); Text("Connecting…").foregroundStyle(Theme.dim) }
                case .confirmPin(let fp):
                    Section {
                        Text(verbatim: fp).font(Theme.monoSmall).textSelection(.enabled)
                        Button("Trust and connect") { Task { await hub.trust(fp) } }
                    } header: { Text("First connection to \(host.host)") }
                    footer: { Text("Compare with `ssh-keygen -l -E sha256 -f /etc/ssh/ssh_host_ed25519_key.pub` on the host.") }
                case .failed(let why):
                    Section { Text(why); Button("Retry") { Task { await hub.start() } } }
                case .noHc(let why):
                    Section { Text("No herdr on this host (\(why)). The shell still works.").foregroundStyle(Theme.dim) }
                case .live:
                    if let p = hub.problem {
                        Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.orange)
                    }
                    Section {
                        NavigationLink { CompanyScreen(hub: hub, host: current) } label: {
                            Label("Company", systemImage: "building.2")
                        }
                        NavigationLink { SpendScreen(hub: hub) } label: {
                            Label("Spend", systemImage: "chart.bar")
                        }
                        NavigationLink { LayoutsScreen(hub: hub, host: current) } label: {
                            Label("Layouts", systemImage: "square.grid.2x2")
                        }
                        if let p = FocusPins.shared.pin, p.hostId == host.id {
                            NavigationLink { FocusScreen(hub: hub, host: current) } label: { Label("Focus · \(p.name)", systemImage: "pin.fill") }
                        }
                        Button { startingAgent = true } label: { Label("Start agent", systemImage: "plus.circle") }
                            .accessibilityIdentifier("host.startAgent")
                    }
                    if !hub.needsYou.isEmpty {
                        Section("Needs you") {
                            ForEach(hub.needsYou, id: \.address) { a in
                                row(a, hub)
                                PromptAnswers(hub: hub, agent: a, host: current, compact: true)
                            }
                        }
                    }
                    Section("Agents") {
                        if hub.others.isEmpty { Text("No other agents running").foregroundStyle(Theme.dim) }
                        ForEach(hub.others, id: \.address) { row($0, hub) }
                    }
                }
            }
            Section {
                NavigationLink { TerminalScreen(host: current, command: nil) } label: {
                    Label("Shell", systemImage: "terminal")
                }
                NavigationLink { FilesRoot(host: current) } label: {
                    Label("Files", systemImage: "folder")
                }
                NavigationLink { ForwardsScreen(host: current) } label: {
                    Label("Port forwards", systemImage: "point.3.connected.trianglepath.dotted")
                }
                if hub?.phase == .live {
                    NavigationLink { TerminalScreen(host: current, command: hub?.attachCommand(nil)) } label: {
                        Label("hc picker", systemImage: "list.bullet.rectangle")
                    }
                }
            }
        }
        .navigationTitle(host.name)
        .refreshable { await hub?.stop(); await hub?.start() }
        .task {
            if hub == nil { hub = connections.hub(for: current, store: store) }
            await hub?.startIfNeeded()
        }
        .navigationDestination(item: $chatting) { a in if let hub { ChatView(hub: hub, agent: a, host: current) } }
        .navigationDestination(item: $launched) { a in TerminalScreen(host: current, command: hub?.attachCommand(a.address)) }
        .sheet(isPresented: $startingAgent, onDismiss: { launched = justStarted; justStarted = nil }) {
            if let hub { StartAgentSheet(hub: hub, host: current) { justStarted = $0 } }
        }
        .sheet(item: $peeking) { a in
            NavigationStack {
                ScrollView { Text(peekText).font(Theme.monoSmall).frame(maxWidth: .infinity, alignment: .leading).padding() }
                    .navigationTitle(a.name).navigationBarTitleDisplayMode(.inline)
                    .task { peekText = "…"; peekText = await hub?.peek(a.address) ?? "" }
            }
            .presentationDetents([.medium, .large])
        }
    }

    private func row(_ a: AgentRow, _ hub: HubController) -> some View {
        NavigationLink { TerminalScreen(host: current, command: hub.attachCommand(a.address)) } label: {
            HStack(spacing: 10) {
                Circle().fill(color(a)).frame(width: 9, height: 9)
                VStack(alignment: .leading, spacing: 2) {
                    Text(a.name).lineLimit(1)
                    Text(subtitle(a)).font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
                }
            }
        }
        .contextMenu {
            Button("Peek", systemImage: "eye") { peeking = a }
            pinButton(a)
            if a.hasTranscript {
                NavigationLink { ChatView(hub: hub, agent: a, host: current) } label: { Label("Chat", systemImage: "bubble.left.and.bubble.right") }
                NavigationLink { ChangesView(hub: hub, agent: a) } label: { Label("Changes", systemImage: "plusminus") }
            }
        }
        .swipeActions(edge: .leading) { Button("Peek") { peeking = a }.tint(.indigo); pinButton(a).tint(.orange) }
        .swipeActions(edge: .trailing) {
            if a.hasTranscript { Button("Chat") { chatting = a }.tint(Theme.accent) }
        }
    }

    private func pinButton(_ a: AgentRow) -> some View {
        let on = FocusPins.shared.isPinned(host: host.id, address: a.address)
        return Button(on ? "Unpin" : "Pin", systemImage: on ? "pin.slash" : "pin") { FocusPins.shared.toggle(host: host.id, address: a.address, name: a.name) }
    }

    private func subtitle(_ a: AgentRow) -> String {
        var s = a.blocked ? "blocked · \(a.blockedKind ?? "needs input")" : a.state
        if let m = a.message, !m.isEmpty { s += " · \(m)" }
        return s
    }

    private func color(_ a: AgentRow) -> Color {
        switch a.state {
        case "blocked": .orange
        case "working": .green
        case "error": .red
        default: .gray
        }
    }
}

extension AgentRow: Identifiable { public var id: String { address } }
