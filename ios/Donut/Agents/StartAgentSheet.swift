import SwiftUI

/// Start an agent from the phone: pick a template (hc `templates.list`) and a folder on the host
/// (browsed over SFTP), type or dictate the first prompt, launch (`terminal.run`). The new agent
/// shows on the dashboard through hc's own events; `onStarted` opens it in a tab.
struct StartAgentSheet: View {
    let hub: HubController
    let host: Host
    let onStarted: (StartedAgent) -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(HostConnections.self) private var connections
    /// Folder picker pages pushed on the sheet ("" is the home folder).
    @State private var nav: [String] = []
    @State private var files: FilesController?
    @State private var templates: [AgentTemplate] = []
    @State private var templatesProblem: String?
    @State private var loadingTemplates = true
    /// nil: plain Claude.
    @State private var template: String?
    /// nil: hc's default folder.
    @State private var cwd: String?
    @State private var name = ""
    @State private var prompt = ""
    @State private var dictation = Dictation()
    @State private var launching = false
    @State private var error: String?

    private var selected: AgentTemplate? { templates.first { $0.name == template } }

    var body: some View {
        NavigationStack(path: $nav) {
            Form {
                Section {
                    Picker("Template", selection: $template) {
                        Text("Claude (no template)").tag(String?.none)
                        ForEach(templates, id: \.name) { t in
                            Text(t.error == nil ? t.name : "\(t.name) (unusable)").tag(Optional(t.name))
                        }
                    }
                    .accessibilityIdentifier("start.template")
                    if loadingTemplates { HStack { ProgressView(); Text("Reading templates…").foregroundStyle(Theme.dim) } }
                    if let t = selected {
                        if !t.description.isEmpty { Text(t.description).font(.footnote).foregroundStyle(Theme.dim) }
                        if let e = t.error { Text(e).font(.footnote).foregroundStyle(.orange) }
                        else if !t.command.isEmpty { Text(verbatim: t.command).font(Theme.monoSmall).foregroundStyle(Theme.dim) }
                    }
                    if let p = templatesProblem { Text(p).font(.footnote).foregroundStyle(.orange) }
                } header: { Text("What") }

                Section {
                    NavigationLink(value: "") {
                        LabeledContent("Folder") {
                            Text(cwd.map { ($0 as NSString).lastPathComponent } ?? "Default").lineLimit(1)
                        }
                    }
                    .accessibilityIdentifier("start.folder")
                    if let cwd { Text(verbatim: cwd).font(Theme.monoSmall).foregroundStyle(Theme.dim).lineLimit(2) }
                    TextField("Name (optional)", text: $name)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                        .accessibilityIdentifier("start.name")
                } header: { Text("Where") }

                Section {
                    TextEditor(text: $prompt)
                        .frame(minHeight: 120)
                        .accessibilityIdentifier("start.prompt")
                    if dictation.isListening || !dictation.partial.isEmpty {
                        Text(dictation.partial.isEmpty ? "Listening…" : dictation.partial).foregroundStyle(.secondary)
                    }
                    if case .denied(let why) = dictation.state { Text(why).font(.footnote).foregroundStyle(.orange) }
                    if case .failed(let why) = dictation.state { Text(why).font(.footnote).foregroundStyle(.orange) }
                    else if !dictation.available { Text(Dictation.unavailableMessage).font(.footnote).foregroundStyle(.orange) }
                    Button { Task { await dictation.toggle() } } label: {
                        Label(dictation.isListening ? "Stop" : "Dictate", systemImage: dictation.isListening ? "stop.circle.fill" : "mic.fill")
                    }
                    .tint(dictation.isListening ? .red : Theme.accent)
                    .disabled(!dictation.available)
                } header: { Text("First prompt") }

                if let error {
                    Section { Text(error).foregroundStyle(Theme.danger) }
                }
            }
            .navigationTitle("Start agent")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dictation.stop(); dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if launching { ProgressView() } else {
                        Button("Launch") { Task { await launch() } }
                            .disabled(selected?.error != nil)
                            .accessibilityIdentifier("start.launch")
                    }
                }
            }
            .navigationDestination(for: String.self) { p in
                if let files {
                    FolderPicker(files: files, path: p.isEmpty ? nil : p) { picked in
                        cwd = picked
                        nav.removeAll()
                    }
                }
            }
            .interactiveDismissDisabled(launching)
            .task {
                if files == nil { files = connections.files(for: host) }
                await loadTemplates()
            }
            .onAppear {
                dictation.onFinal = { said in
                    prompt += (prompt.isEmpty || prompt.hasSuffix(" ") || prompt.hasSuffix("\n") ? "" : " ") + said
                }
            }
        }
    }

    private func loadTemplates() async {
        guard let h = hub.hub else { templatesProblem = "Not connected to hc"; loadingTemplates = false; return }
        let list = await h.templates()
        templates = list.templates
        templatesProblem = list.problem
        loadingTemplates = false
    }

    private func launch() async {
        guard let h = hub.hub else { error = "Not connected to hc"; return }
        dictation.stop()
        launching = true
        defer { launching = false }
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        let spec = StartAgentSpec(template: template, cwd: cwd, prompt: prompt, name: trimmed.isEmpty ? nil : trimmed)
        do {
            let started = try await h.startAgent(spec: spec)
            onStarted(started)
            dismiss()
        } catch {
            self.error = TerminalController.describe(error)
        }
    }
}

/// One folder's subfolders over the host's shared SFTP connection (`path` nil: the home folder).
/// "Use this folder" picks it; the sheet then pops back to its form.
struct FolderPicker: View {
    let files: FilesController
    let path: String?
    let onPick: (String) -> Void
    @State private var resolved: String?
    @State private var folders: [FileEntry] = []
    @State private var error: String?
    @State private var loading = true

    var body: some View {
        List {
            if let dir = resolved {
                Section {
                    Button { onPick(dir) } label: { Label("Use this folder", systemImage: "checkmark.circle") }
                        .accessibilityIdentifier("folder.use")
                    Text(verbatim: dir).font(Theme.monoSmall).foregroundStyle(Theme.dim)
                }
                if dir != "/" {
                    NavigationLink(value: pathParent(path: dir)) { Label("..", systemImage: "arrow.turn.left.up") }
                }
            }
            if let error { Text(error).foregroundStyle(Theme.danger).font(.footnote) }
            ForEach(folders) { f in
                NavigationLink(value: f.path) { Label(f.name, systemImage: f.isSymlink ? "link" : "folder") }
            }
        }
        .overlay { if loading && folders.isEmpty { ProgressView() } }
        .navigationTitle(resolved.map { $0 == "/" ? "/" : ($0 as NSString).lastPathComponent } ?? "Files")
        .navigationBarTitleDisplayMode(.inline)
        .task { await load() }
    }

    private func load() async {
        loading = true
        defer { loading = false }
        await files.start()
        switch files.phase {
        case .ready(let home): resolved = path ?? home
        case .failed(let why): error = why; return
        case .connecting: return
        }
        guard let remote = files.files, let dir = resolved else { return }
        do {
            // Hidden folders are rarely where work happens; keep the list short.
            folders = try await remote.list(dir: dir).filter { $0.isDir && !$0.name.hasPrefix(".") }
            error = nil
        } catch {
            self.error = TerminalController.describe(error)
        }
    }
}

extension StartedAgent: Identifiable { public var id: String { address } }
