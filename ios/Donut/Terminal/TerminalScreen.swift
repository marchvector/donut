import Network
import SwiftUI

struct TerminalScreen: View {
    @Environment(HostStore.self) private var store
    @Environment(\.scenePhase) private var scenePhase
    let host: Host
    /// Overrides the host's start command (e.g. `hc attach t3`).
    var command: String? = nil
    @State private var controller: TerminalController?

    var body: some View {
        Group {
            if let c = controller {
                content(c)
            } else {
                ProgressView()
            }
        }
        .navigationTitle(controller?.title.isEmpty == false ? controller!.title : host.name)
        .navigationBarTitleDisplayMode(.inline)
        .toolbarBackground(Color(TerminalGridView.background), for: .navigationBar)
        .task {
            if controller == nil {
                let id = host.id
                var h = host
                if let command { h.startCommand = command }
                controller = TerminalController(host: h) { [store] pin in store.setPin(pin, for: id) }
            }
            await controller?.connect()
        }
        .onDisappear { Task { await controller?.disconnect() } }
        .onChange(of: scenePhase) { _, p in if p == .active { controller?.networkChanged() } }
        .sheet(isPresented: Binding(get: { controller?.composing ?? false }, set: { controller?.composing = $0 })) {
            if let c = controller { ComposeSheet(controller: c) }
        }
        .task { for await _ in NetworkChanges.stream() { controller?.networkChanged() } }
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
                    .ignoresSafeArea(.container, edges: .bottom)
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
