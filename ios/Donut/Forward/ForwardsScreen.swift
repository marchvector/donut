import SafariServices
import SwiftUI

/// Port forwards for one host (`ssh -L`): reach a dev server on the host from this phone.
/// Pages open in an in-app browser, because switching to Safari would suspend donut and with it
/// the tunnel.
@MainActor @Observable
final class ForwardsController {
    struct Item: Identifiable {
        let id = UUID()
        let forward: PortForward
        var url: URL { URL(string: "http://localhost:\(forward.localPort())")! }
    }

    private(set) var items: [Item] = []
    private(set) var error: String?
    private var ssh: SshSession?
    let host: Host

    init(host: Host) { self.host = host }

    func add(remotePort: UInt16, remoteHost: String) async {
        do {
            if ssh == nil || ssh?.isClosed() == true {
                ssh = try await SshSession.connect(target: host.target, signer: try DeviceKey.loadOrCreate())
            }
            guard let ssh else { return }
            // Same port locally when free, so links the server prints keep working.
            let f: PortForward
            if let same = try? await ssh.forwardLocal(localPort: remotePort, remoteHost: remoteHost, remotePort: remotePort) {
                f = same
            } else {
                f = try await ssh.forwardLocal(localPort: 0, remoteHost: remoteHost, remotePort: remotePort)
            }
            items.append(Item(forward: f))
            error = nil
        } catch {
            self.error = TerminalController.describe(error)
        }
    }

    func remove(_ item: Item) {
        item.forward.stop()
        items.removeAll { $0.id == item.id }
    }

    func stopAll() async {
        items.forEach { $0.forward.stop() }
        items = []
        await ssh?.disconnect()
        ssh = nil
    }
}

struct ForwardsScreen: View {
    let host: Host
    @State private var c: ForwardsController?
    @State private var port = ""
    @State private var remoteHost = "localhost"
    @State private var browsing: URL?

    var body: some View {
        List {
            Section {
                HStack {
                    TextField("Port on \(host.name), e.g. 3000", text: $port).keyboardType(.numberPad)
                        .accessibilityIdentifier("forward.port")
                    Button("Forward") {
                        guard let p = UInt16(port) else { return }
                        Task { await c?.add(remotePort: p, remoteHost: remoteHost); port = "" }
                    }
                    .disabled(UInt16(port) == nil)
                }
                TextField("Remote host", text: $remoteHost)
                    .textInputAutocapitalization(.never).autocorrectionDisabled().font(Theme.monoSmall)
            } footer: {
                Text("Listens on this phone's localhost only. Leave the remote host as localhost for a server on \(host.name) itself.")
            }
            if let e = c?.error { Text(e).foregroundStyle(Theme.danger).font(.footnote) }
            if let items = c?.items, !items.isEmpty {
                Section("Active") {
                    ForEach(items) { item in
                        HStack {
                            VStack(alignment: .leading) {
                                Text("localhost:\(item.forward.localPort())").font(Theme.mono)
                                Text("→ \(item.forward.remote()) · \(item.forward.activeConnections()) open")
                                    .font(.caption).foregroundStyle(Theme.dim)
                            }
                            Spacer()
                            Button("Open") { browsing = item.url }.buttonStyle(.bordered)
                        }
                        .swipeActions { Button("Stop", role: .destructive) { c?.remove(item) } }
                    }
                }
            }
        }
        .navigationTitle("Port forwards")
        .navigationBarTitleDisplayMode(.inline)
        .task {
            if c == nil { c = ForwardsController(host: host) }
            #if DEBUG
            let args = ProcessInfo.processInfo.arguments
            if let i = args.firstIndex(of: "--forward"), i + 1 < args.count, let p = UInt16(args[i + 1]) {
                await c?.add(remotePort: p, remoteHost: "localhost")
                browsing = c?.items.last?.url
            }
            #endif
        }
        .onDisappear { Task { await c?.stopAll() } }
        .sheet(item: $browsing) { InAppBrowser(url: $0).ignoresSafeArea() }
    }
}

extension URL: @retroactive Identifiable { public var id: String { absoluteString } }

struct InAppBrowser: UIViewControllerRepresentable {
    let url: URL
    func makeUIViewController(context: Context) -> SFSafariViewController { SFSafariViewController(url: url) }
    func updateUIViewController(_ vc: SFSafariViewController, context: Context) {}
}
