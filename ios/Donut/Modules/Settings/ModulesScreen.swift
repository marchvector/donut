import SwiftUI

/// Settings → Modules (#71): every module for this host, in the person's order (drag to reorder),
/// each with its switch, its settings, and, when the host lacks what it needs, the hint (greyed)
/// and a Set up action. Below: what the capability probe found, and Check again.
struct ModulesScreen: View {
    let host: Host
    let modules: ModulesController
    let hub: HubController
    @State private var editing: ModuleStatus?
    @State private var settingUp: ModuleStatus?

    var body: some View {
        List {
            Section {
                ForEach(modules.statuses) { s in row(s) }
                    .onMove { modules.move(fromOffsets: $0, toOffset: $1) }
            } header: {
                Text("Modules")
            } footer: {
                Text("Choices are kept for this host. Drag a module (or tap Edit) to change the order of tabs and columns. A greyed module needs something this host doesn't have yet.")
            }
            HostFactsSection(modules: modules)
        }
        .navigationTitle("Modules")
        .toolbar { EditButton() }
        .navigationDestination(item: $editing) { s in ModuleSettingsScreen(id: s.id, modules: modules) }
        .navigationDestination(item: $settingUp) { s in
            SetupModule(ctx: ModuleContext(host: host, status: s, modules: modules, hub: hub, placement: .phone), action: s.setupAction)
        }
    }

    private func row(_ s: ModuleStatus) -> some View {
        let spec = ModulesController.spec(s.id)
        return VStack(alignment: .leading, spacing: 6) {
            Toggle(isOn: Binding(get: { s.enabled }, set: { modules.setEnabled(s.id, $0) })) {
                HStack(spacing: 10) {
                    Image(systemName: ModuleIcon.of(s.id)).frame(width: 24)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(s.title)
                        Text(spec?.summary ?? "").font(.caption).foregroundStyle(Theme.dim)
                    }
                }
                .foregroundStyle(s.state == .unavailable ? AnyShapeStyle(Theme.dim) : AnyShapeStyle(.primary))
            }
            .accessibilityIdentifier("modules.toggle.\(s.id)")
            if let hint = s.hint, s.state == .unavailable || s.state == .checking {
                Text(hint).font(.caption).foregroundStyle(s.state == .unavailable ? AnyShapeStyle(.orange) : AnyShapeStyle(Theme.dim))
                    .accessibilityIdentifier("modules.hint.\(s.id)")
            }
            HStack(spacing: 16) {
                if !(spec?.settings.isEmpty ?? true) {
                    Button("Settings") { editing = s }
                        .buttonStyle(.borderless)
                        .accessibilityIdentifier("modules.settings.\(s.id)")
                }
                if s.state == .unavailable, s.setupAction != nil {
                    Button("Set up") { settingUp = s }
                        .buttonStyle(.borderless)
                        .accessibilityIdentifier("modules.setup.\(s.id)")
                }
            }
            .font(.footnote)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("modules.row.\(s.id)")
    }
}

/// One module's settings (main-plus's options for it) and its switch.
struct ModuleSettingsScreen: View {
    let id: String
    let modules: ModulesController

    var body: some View {
        let spec = ModulesController.spec(id)
        Form {
            Toggle("On", isOn: Binding(get: { modules.status(id)?.enabled ?? false }, set: { modules.setEnabled(id, $0) }))
                .accessibilityIdentifier("module-settings.enabled")
            ForEach(spec?.settings ?? [], id: \.key) { set in
                Section {
                    switch set.kind {
                    case .choice:
                        Picker(set.label, selection: Binding(get: { modules.value(id, set.key) }, set: { modules.setValue(id, set.key, $0) })) {
                            ForEach(set.choices, id: \.value) { c in Text(c.label).tag(c.value) }
                        }
                        .accessibilityIdentifier("module-settings.\(set.key)")
                    case .switch:
                        Toggle(set.label, isOn: Binding(get: { modules.value(id, set.key) == "true" },
                                                        set: { modules.setValue(id, set.key, $0 ? "true" : "false") }))
                        .accessibilityIdentifier("module-settings.\(set.key)")
                    case .list:
                        ListSettingField(label: set.label, value: modules.value(id, set.key)) { modules.setValue(id, set.key, $0) }
                            .accessibilityIdentifier("module-settings.\(set.key)")
                    }
                } footer: {
                    Text(set.description)
                }
            }
        }
        .navigationTitle(spec?.title ?? id)
    }
}

/// What the capability probe found on the host, and Check again.
struct HostFactsSection: View {
    let modules: ModulesController

    var body: some View {
        Section {
            if let f = modules.facts {
                fact("System", f.os.map { os in f.packageManager.map { "\(os) · \($0)" } ?? os }, key: "os")
                fact("herdr (hc)", f.hc.map { $0 ? (f.hcVersion ?? "installed") : "not installed" }, key: "hc")
                fact("herdr-app layout", f.herdrAppDoc.map { $0 ? "yes" : "no" }, key: "herdr-app")
                fact("git", f.git.map { $0 ? "installed" : "not installed" }, key: "git")
                fact("GitHub CLI", f.gh.map { gh in gh ? auth(f.ghAuth) : "not installed" }, key: "gh")
                fact("twg", f.twg.map { twg in twg ? auth(f.twgAuth) : "not installed" }, key: "twg")
                fact("cswap", f.cswap.map { $0 ? "installed" : "not installed" }, key: "cswap")
                fact("Claude Code", f.claude.map { $0 ? "installed" : "not installed" }, key: "claude")
                fact("Notifier", f.notifier.map(notifier), key: "notifier")
                if !f.complete {
                    Text("The last check was cut short; what it didn't reach shows as unknown.").font(.caption).foregroundStyle(Theme.dim)
                }
            } else {
                Text(modules.probing ? "Checking…" : "Not checked yet: connect to the host.").foregroundStyle(Theme.dim)
            }
            if let p = modules.probeProblem {
                Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.orange)
            }
            Button {
                Task { await modules.reprobe() }
            } label: {
                HStack { Text("Check again"); if modules.probing { Spacer(); ProgressView() } }
            }
            .disabled(modules.probing)
            .accessibilityIdentifier("modules.reprobe")
        } header: {
            Text("This host")
        } footer: {
            if let f = modules.facts {
                Text("Checked \(Date(timeIntervalSince1970: TimeInterval(f.probedAtMs) / 1000).formatted(.relative(presentation: .named))).")
            }
        }
    }

    private func fact(_ label: String, _ value: String?, key: String) -> some View {
        LabeledContent(label) { Text(value ?? "unknown").foregroundStyle(value == nil ? AnyShapeStyle(Theme.dim) : AnyShapeStyle(.primary)) }
            .accessibilityIdentifier("modules.fact.\(key)")
    }

    private func auth(_ a: AuthState?) -> String {
        switch a {
        case .ok?: "signed in"
        case .loggedOut?: "not signed in"
        case .keychainLocked?: "keychain locked"
        case nil: "installed"
        }
    }

    private func notifier(_ n: NotifierState) -> String {
        switch n {
        case .running: "running"
        case .installed: "installed, not running"
        case .missing: "not installed"
        }
    }
}

/// A list setting (watched repos, project keys): names separated by commas, saved on Return. The
/// core checks every item; a list it refuses stays in the field, marked, until it's fixed.
struct ListSettingField: View {
    let label: String
    let value: String
    let save: (String) -> Bool
    @State private var text: String?
    @State private var refused = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            TextField(label, text: Binding(get: { text ?? value }, set: { text = $0; refused = false }), axis: .vertical)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .onSubmit { commit() }
                .submitLabel(.done)
            if refused {
                Text("Something in this list isn't a name donut accepts.").font(.caption).foregroundStyle(.orange)
            }
        }
        .onDisappear { commit() }
    }

    private func commit() {
        guard let t = text else { return }
        if save(t) { text = nil } else { refused = true }
    }
}
