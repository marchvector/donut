import Network
import SwiftUI

struct TerminalScreen: View {
    @Environment(HostStore.self) private var store
    @Environment(SessionStore.self) private var sessions
    @Environment(\.scenePhase) private var scenePhase
    @Environment(WindowModel.self) private var window
    @Environment(\.dismiss) private var dismiss
    let host: Host
    /// Overrides the host's start command (e.g. `hc attach t3`).
    var command: String? = nil
    /// Show this already-open session (⌘T, ⌘1-9, the sessions sheet) instead of opening one.
    var sessionId: String? = nil
    /// Registers this screen with its window for the keyboard shortcuts.
    @State private var token = UUID()
    /// The session on screen; the strip above switches it without leaving this screen.
    @State private var currentId: String?

    private var current: SessionStore.Session? { currentId.flatMap { sessions.session($0) } }

    var body: some View {
        VStack(spacing: 0) {
            if sessions.sessions.count > 1 { SessionStrip(currentId: $currentId) }
            if let s = current {
                content(s.controller).id(s.id)
            } else {
                ProgressView().frame(maxHeight: .infinity)
            }
        }
        .background(Color(TerminalGridView.background))
        // The host's name is ours; the remote title (set by whatever runs) only goes in the chips.
        .navigationTitle(current?.hostName ?? host.name)
        .navigationBarTitleDisplayMode(.inline)
        .toolbarBackground(Color(TerminalGridView.background), for: .navigationBar)
        .toolbar {
            if let s = current {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Button("Close session", systemImage: "xmark", role: .destructive) { closeCurrent(s.id) }
                    } label: { Image(systemName: "ellipsis.circle") }
                }
            }
        }
        .task {
            if currentId == nil, let sid = sessionId, sessions.session(sid) != nil { currentId = sid }
            if currentId == nil {
                let id = host.id
                currentId = sessions.open(host: host, command: command) { [store] pin in store.setPin(pin, for: id) }.id
            }
        }
        .onAppear {
            window.attach(.init(token: token, currentId: { currentId }, select: { currentId = $0 }, close: {
                if let id = currentId { closeCurrent(id) }
            }))
        }
        .onDisappear { window.detach(token) }
        .onChange(of: scenePhase) { _, p in if p == .active { sessions.networkChanged() } }
        .sheet(isPresented: Binding(get: { current?.controller.composing ?? false }, set: { current?.controller.composing = $0 })) {
            if let c = current?.controller { ComposeSheet(controller: c) }
        }
        .task { for await _ in NetworkChanges.stream() { sessions.networkChanged() } }
    }

    private func closeCurrent(_ id: String) {
        let next = sessions.sessions.first { $0.id != id }?.id
        sessions.close(id)
        currentId = next
        // Nothing left to show: leave the screen rather than spin.
        if next == nil { dismiss() }
    }

    @ViewBuilder
    private func content(_ c: TerminalController) -> some View {
        switch c.phase {
        case .idle, .connecting:
            VStack(spacing: 8) {
                ProgressView()
                Text("Connecting to \(host.subtitle)").font(.footnote).foregroundStyle(Theme.dim)
            }
        case .live, .ended:
            ZStack(alignment: .bottom) {
                TerminalGrid(controller: c)
                    // The grid keeps itself above the keyboard (TerminalGridContainer).
                    .ignoresSafeArea([.container, .keyboard], edges: .bottom)
                    #if DEBUG
                    .task { if ProcessInfo.processInfo.arguments.contains("--compose") { try? await Task.sleep(for: .seconds(1)); c.composing = true } }
                    #endif
                if let stale = c.staleSeconds, case .live = c.phase {
                    Label("No contact for \(stale)s; mosh will catch up", systemImage: "antenna.radiowaves.left.and.right.slash")
                        .font(.footnote).padding(8).background(.thinMaterial, in: .capsule).padding()
                        .frame(maxHeight: .infinity, alignment: .top)
                }
                if let n = c.notice {
                    Text(n).font(.footnote).padding(8).background(.thinMaterial, in: .rect(cornerRadius: 8)).padding()
                        .frame(maxHeight: .infinity, alignment: .top)
                        .task { try? await Task.sleep(for: .seconds(5)); c.notice = nil }
                }
                if case .ended(let why) = c.phase {
                    HStack {
                        Text(why).font(.footnote)
                        Spacer()
                        Button("Reconnect") { Task { await c.disconnect(); await c.connect() } }
                    }
                    .padding(10).background(.thinMaterial, in: .rect(cornerRadius: 10)).padding()
                }
            }
            .background(Color(TerminalGridView.background))
        case .confirmPin(let fp):
            Form {
                Section {
                    Text(verbatim: fp).font(Theme.monoSmall).textSelection(.enabled)
                } header: {
                    Text("First connection to \(host.host)")
                } footer: {
                    Text("Compare with `ssh-keygen -l -E sha256 -f /etc/ssh/ssh_host_ed25519_key.pub` on the host. Scanning the enrolment QR skips this.")
                }
                Button("Trust and connect") { Task { await c.trust(fp) } }
            }
        case .pinMismatch(let expected, let got):
            ContentUnavailableView {
                Label("Host key changed", systemImage: "exclamationmark.shield")
            } description: {
                Text("Expected \(expected)\nGot \(got)\n\nThis can mean the host was reinstalled, or someone is in the middle. Not connecting.")
                    .font(Theme.monoSmall)
            }
        case .failed(let why):
            ContentUnavailableView {
                Label("Couldn't connect", systemImage: "bolt.horizontal")
            } description: {
                Text(why)
            } actions: {
                Button("Retry") { Task { await c.connect() } }
            }
        }
    }
}

/// Emits when the device's network path changes (Wi-Fi <-> cellular, VPN up/down).
enum NetworkChanges {
    static func stream() -> AsyncStream<Void> {
        AsyncStream { cont in
            let monitor = NWPathMonitor()
            var first = true
            monitor.pathUpdateHandler = { _ in
                if first { first = false; return }
                cont.yield()
            }
            monitor.start(queue: DispatchQueue(label: "donut.netpath"))
            cont.onTermination = { _ in monitor.cancel() }
        }
    }
}
