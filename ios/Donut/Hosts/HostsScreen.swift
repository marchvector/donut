import SwiftUI

struct HostsScreen: View {
    @Environment(HostStore.self) private var store
    @State private var editing: Host?
    @State private var scanning = false
    @State private var showKey = false

    var body: some View {
        NavigationStack {
            List {
                ForEach(store.hosts) { h in
                    NavigationLink(value: h) {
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
            .navigationDestination(for: Host.self) { TerminalScreen(host: $0) }
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button { showKey = true } label: { Image(systemName: "key") }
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
        }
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
