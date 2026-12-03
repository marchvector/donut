import SwiftUI

/// Where a `donut://` link (or, later, a push notification) asks to go.
enum Route: Hashable {
    case host(UUID)
    case terminal(UUID, command: String?)
    case files(UUID)
    case company(UUID)
    case chat(UUID, address: String)
    case forwards(UUID)
    /// Every saved host at once (FleetScreen).
    case fleet
    case focus(UUID)
}

/// `donut://host/<uuid>` opens a host; `donut://host/<uuid>/agent/<address>` opens that agent;
/// `donut://host/<uuid>/shell` opens a shell. Nothing connects without a saved, pinned host.
func parseRoute(_ url: URL, hosts: [Host]) -> [Route]? {
    guard url.scheme == "donut", url.host() == "host" else { return nil }
    let parts = url.pathComponents.filter { $0 != "/" }
    // Only saved hosts whose key is already pinned: a link can never start a first connection.
    guard let first = parts.first, let id = UUID(uuidString: first), hosts.contains(where: { $0.id == id && $0.pin != nil }) else { return nil }
    switch parts.dropFirst().first {
    case "agent" where parts.count >= 3:
        let address = parts[2...].joined(separator: "/")
        guard isValidAddress(address: address) else { return nil }
        return [.host(id), .terminal(id, command: attachCommand(address: address))]
    case "shell": return [.host(id), .terminal(id, command: nil)]
    case "files": return [.host(id), .files(id)]
    case "company": return [.host(id), .company(id)]
    case "forwards": return [.host(id), .forwards(id)]
    case "focus": return [.host(id), .focus(id)]
    case "chat" where parts.count >= 3:
        let address = parts[2...].joined(separator: "/")
        guard isValidAddress(address: address) else { return nil }
        return [.host(id), .chat(id, address: address)]
    default: return [.host(id)]
    }
}

struct HostsScreen: View {
    @Environment(HostStore.self) private var store
    @Environment(HostConnections.self) private var connections
    @Environment(SessionStore.self) private var sessions
    @Environment(AppLock.self) private var lock
    /// A link or notification tap that arrived while locked; applied after unlock.
    @State private var pending: [Route]?
    @State private var showSessions = false
    @State private var path: [Route] = []
    @State private var editing: Host?
    @State private var scanning = false
    @State private var showKey = false

    var body: some View {
        NavigationStack(path: $path) {
            List {
                if !store.hosts.isEmpty {
                    NavigationLink(value: Route.fleet) { Label("Fleet: all hosts", systemImage: "square.stack.3d.up") }
                        .accessibilityIdentifier("open-fleet")
                }
                ForEach(store.hosts) { h in
                    NavigationLink(value: Route.host(h.id)) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(h.name).font(.headline)
                            Text(h.subtitle).font(Theme.monoSmall).foregroundStyle(Theme.dim)
                        }
                    }
                    .swipeActions {
                        Button("Edit") { editing = h }.tint(.gray)
                    }
                }
                .onDelete { store.remove(at: $0) }
            }
            .overlay {
                if store.hosts.isEmpty {
                    ContentUnavailableView {
                        Label("No hosts", systemImage: "terminal")
                    } description: {
                        Text("Scan your Mac's enrolment QR, or add a host by hand. Add this phone's key to the host's authorized_keys first.")
                    } actions: {
                        Button("Scan QR") { scanning = true }.buttonStyle(.borderedProminent)
                        Button("This phone's key") { showKey = true }
                    }
                }
            }
            .navigationTitle("donut")
            .navigationDestination(for: Route.self) { route in
                switch route {
                case .host(let id):
                    if let h = store.hosts.first(where: { $0.id == id }) { HostScreen(host: h) }
                case .terminal(let id, let command):
                    if let h = store.hosts.first(where: { $0.id == id }) { TerminalScreen(host: h, command: command) }
                case .files(let id):
                    if let h = store.hosts.first(where: { $0.id == id }) { FilesRoot(host: h) }
                case .company(let id):
                    if let h = store.hosts.first(where: { $0.id == id }) { CompanyRoot(host: h) }
                case .forwards(let id):
                    if let h = store.hosts.first(where: { $0.id == id }) { ForwardsScreen(host: h) }
                case .chat(let id, let address):
                    if let h = store.hosts.first(where: { $0.id == id }) { ChatRoot(host: h, address: address) }
                case .fleet:
                    FleetScreen()
                case .focus(let id):
                    if let h = store.hosts.first(where: { $0.id == id }) { FocusRoot(host: h) }
                }
            }
            .onOpenURL { url in if let r = parseRoute(url, hosts: store.hosts) { go(r) } }
            // A pinned agent survives relaunch: reopen its focus view (pinned host keys only).
            .task { if let p = FocusPins.shared.takeLaunchRestore(), path.isEmpty, store.hosts.contains(where: { $0.id == p.hostId && $0.pin != nil }) { go([.host(p.hostId), .focus(p.hostId)]) } }
            .onReceive(NotificationCenter.default.publisher(for: PushDelegate.tapped)) { n in
                // The route id is the one this app gave the host when it registered for pushes, so
                // only that host's notifier can produce it.
                guard let route = n.userInfo?["route"] as? String, let id = UUID(uuidString: route),
                      let address = n.userInfo?["address"] as? String, isValidAddress(address: address),
                      let h = store.hosts.first(where: { $0.id == id && $0.pin != nil }) else { return }
                go([.host(h.id), .chat(h.id, address: address)])
            }
            .onChange(of: path) { _, p in
                // Connections stay up while their host is anywhere in the stack.
                // The fleet keeps every host's connection while it is in the stack.
                connections.retain(p.contains(.fleet) ? Set(store.hosts.map(\.id))
                                   : Set(p.compactMap { if case .host(let id) = $0 { id } else { nil } }))
            }
            .onChange(of: lock.locked) { _, locked in
                if !locked, let r = pending { pending = nil; path = r }
            }
            #if DEBUG
            // Simulator automation: `simctl launch <dev> dev.donut.app --open-url donut://…`
            .task {
                let args = ProcessInfo.processInfo.arguments
                // `--preopen-agent t1`: open a background session first (multi-session testing).
                if let i = args.firstIndex(of: "--preopen-agent"), i + 1 < args.count, let h = store.hosts.first {
                    _ = sessions.open(host: h, command: attachCommand(address: args[i + 1])) { _ in }
                }
                if let i = args.firstIndex(of: "--open-url"), i + 1 < args.count,
                   let url = URL(string: args[i + 1]), let r = parseRoute(url, hosts: store.hosts) { go(r) }
                // `--push-tap '{"donut":{"core":…,"address":…}}'` simulates tapping a notification.
                if let i = args.firstIndex(of: "--push-tap"), i + 1 < args.count,
                   let data = args[i + 1].data(using: .utf8),
                   let info = try? JSONSerialization.jsonObject(with: data) as? [AnyHashable: Any] {
                    try? await Task.sleep(for: .milliseconds(300))
                    PushDelegate.route(info)
                }
            }
            #endif
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button { showKey = true } label: { Image(systemName: "key") }
                }
                if !sessions.sessions.isEmpty {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button { showSessions = true } label: {
                            Label("\(sessions.sessions.count)", systemImage: "rectangle.stack").labelStyle(.titleAndIcon)
                        }
                        .accessibilityLabel("\(sessions.sessions.count) open sessions")
                    }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Button("Scan QR", systemImage: "qrcode.viewfinder") { scanning = true }
                        Button("Add by hand", systemImage: "plus") {
                            editing = Host(name: "", host: "", user: "")
                        }
                    } label: { Image(systemName: "plus") }
                }
            }
            .sheet(item: $editing) { h in HostEditor(host: h) { store.upsert($0) } }
            .sheet(isPresented: $scanning) {
                EnrolmentScanSheet { e in
                    editing = Host(name: e.host.components(separatedBy: ".").first ?? e.host,
                                   host: e.host, port: e.port, user: e.user, home: e.home, pin: e.pin)
                }
            }
            .sheet(isPresented: $showKey) { DeviceKeySheet() }
            .sheet(isPresented: $showSessions) {
                SessionsSheet { s in path = [.host(s.hostId), .terminal(s.hostId, command: s.command)] }
            }
        }
    }
}

extension HostsScreen {
    /// Navigate now, or after unlock: nothing a link or push asks for opens behind the lock.
    func go(_ r: [Route]) {
        if lock.locked && lock.enabled { pending = r } else { path = r }
    }
}

struct HostEditor: View {
    @State var host: Host
    let onSave: (Host) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section("Server") {
                    TextField("Name", text: $host.name)
                    TextField("Host (MagicDNS or IP)", text: $host.host)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                    TextField("Port", value: $host.port, format: .number.grouping(.never)).keyboardType(.numberPad)
                    TextField("User", text: $host.user)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                }
                Section {
                    TextField("Start command (optional)", text: Binding(
                        get: { host.startCommand ?? "" },
                        set: { host.startCommand = $0.isEmpty ? nil : $0 }))
                        .font(Theme.mono).textInputAutocapitalization(.never).autocorrectionDisabled()
                    Toggle("Use mosh", isOn: $host.useMosh)
                } footer: {
                    Text("`hc` opens the herdr agent picker; leave empty for a login shell. mosh keeps the session through network changes and sleep; it needs mosh-server on the host and falls back to SSH without it.")
                }
                Section("Host key") {
                    if let pin = host.pin {
                        Text(verbatim: pin).font(Theme.monoSmall).textSelection(.enabled)
                        Button("Forget pin", role: .destructive) { host.pin = nil }
                    } else {
                        Text("Not pinned. You'll confirm the fingerprint on first connect.").foregroundStyle(Theme.dim)
                    }
                }
            }
            .navigationTitle(host.name.isEmpty ? "New host" : host.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        if host.name.isEmpty { host.name = host.host }
                        onSave(host); dismiss()
                    }
                    .disabled(host.host.isEmpty || host.user.isEmpty)
                }
            }
        }
    }
}

struct DeviceKeySheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(AppLock.self) private var lock
    @State private var line = ""
    @State private var hardware = false

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(verbatim: line).font(Theme.monoSmall).textSelection(.enabled)
                    ShareLink(item: line) { Label("Share", systemImage: "square.and.arrow.up") }
                    Button("Copy", systemImage: "doc.on.doc") { UIPasteboard.general.string = line }
                } header: {
                    Text(hardware ? "Secure Enclave key" : "Software key (Simulator)")
                } footer: {
                    Text("Append this line to ~/.ssh/authorized_keys on each host. The private key never leaves this phone.")
                }
                Section {
                    Toggle("Lock with Face ID", isOn: Binding(get: { lock.enabled }, set: { lock.enabled = $0 }))
                } footer: {
                    Text(lock.unavailable ?? "Locks at launch and after a minute in the background.")
                }
            }
            .navigationTitle("This phone's key")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .task {
                if let k = try? DeviceKey.loadOrCreate() {
                    line = k.publicKeyOpenssh(); hardware = k.isHardwareBacked
                } else {
                    line = "Key unavailable"
                }
            }
        }
    }
}
