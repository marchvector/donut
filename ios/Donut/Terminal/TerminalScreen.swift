import SwiftUI

struct TerminalScreen: View {
    @Environment(HostStore.self) private var store
    @Environment(\.scenePhase) private var scenePhase
    let host: Host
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
                controller = TerminalController(host: host) { [store] pin in store.setPin(pin, for: id) }
            }
            await controller?.connect()
        }
        .onDisappear { Task { await controller?.disconnect() } }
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
