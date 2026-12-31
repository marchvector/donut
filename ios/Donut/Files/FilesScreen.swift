import QuickLook
import SwiftUI
import UniformTypeIdentifiers

/// Entry point from a host: connects, then shows the home folder.
struct FilesRoot: View {
    @Environment(HostConnections.self) private var connections
    let host: Host
    @State private var files: FilesController?

    var body: some View {
        Group {
            switch files?.phase {
            case .ready(let home)?: FolderScreen(controller: files!, path: home)
            case .failed(let why)?:
                ContentUnavailableView {
                    Label("Couldn't open files", systemImage: "externaldrive.badge.xmark")
                } description: { Text(why) } actions: {
                    Button("Retry") { Task { await files?.start() } }
                }
            default: ProgressView("Opening files…")
            }
        }
        .task {
            if files == nil { files = connections.files(for: host) }
            await files?.start()
        }
    }
}

struct FolderScreen: View {
    let controller: FilesController
    let path: String
    /// The repository's status, for git marks beside names (the Files module, #75).
    var git: WorktreeStatus? = nil
    /// Show names starting with a dot (the Files module's `hidden` setting).
    var showHidden = true
    @State private var entries: [FileEntry] = []
    @State private var error: String?
    @State private var loading = true
    @State private var prompt: Prompt?
    @State private var importing = false
    @State private var preview: URL?
    @Environment(\.dynamicTypeSize) private var typeSize

    enum Prompt: Identifiable {
        case newFolder, rename(FileEntry)
        var id: String { switch self { case .newFolder: "new"; case .rename(let e): e.path } }
    }

    var body: some View {
        List {
            if let error { Text(error).foregroundStyle(Theme.danger).font(.footnote) }
            ForEach(shownEntries) { e in
                if e.isDir {
                    NavigationLink { FolderScreen(controller: controller, path: e.path, git: git, showHidden: showHidden) } label: { row(e) }
                        .swipeActions { actions(e) }
                } else {
                    NavigationLink { EditorScreen(controller: controller, entry: e) } label: { row(e) }
                        .swipeActions { actions(e) }
                        .contextMenu { Button("Quick Look", systemImage: "eye") { Task { await quickLook(e) } } }
                }
            }
        }
        .overlay { if loading && entries.isEmpty { ProgressView() } else if entries.isEmpty && error == nil { ContentUnavailableView("Empty folder", systemImage: "folder") } }
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await load() }
        .task { await load() }
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button("New folder", systemImage: "folder.badge.plus") { prompt = .newFolder }
                    Button("Upload from Files", systemImage: "square.and.arrow.up") { importing = true }
                } label: { Image(systemName: "plus") }
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            Task { await upload(result) }
        }
        .alert(promptTitle, isPresented: Binding(get: { prompt != nil }, set: { if !$0 { prompt = nil } }), presenting: prompt) { p in
            PromptField(prompt: p) { name in Task { await apply(p, name) } }
        }
        .quickLookPreview($preview)
    }

    private var title: String { path == "/" ? "/" : (path as NSString).lastPathComponent }
    private var shownEntries: [FileEntry] { showHidden ? entries : entries.filter { !$0.name.hasPrefix(".") } }
    private var promptTitle: String {
        if case .rename = prompt { return "Rename" }
        return "New folder"
    }

    /// A file name as text: a newline or other control character in it is shown as a visible
    /// escape (`weird\nname.txt`), never as a line break that hides the rest of the name or makes
    /// it look like another file's.
    static func shown(_ name: String) -> String {
        var out = ""
        for u in name.unicodeScalars {
            switch u {
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            // Controls, and format characters (bidi overrides, zero-width) except the joiner emoji use.
            case _ where u.properties.generalCategory == .control || (u.properties.generalCategory == .format && u != "\u{200D}"):
                out += String(format: "\\u{%04X}", u.value)
            default: out.unicodeScalars.append(u)
            }
        }
        return out
    }

    private func row(_ e: FileEntry) -> some View {
        Label {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    // One line normally; at the accessibility sizes a name wraps instead of losing
                    // its end (".donut-…"), since the end is what tells files apart.
                    Text(Self.shown(e.name)).lineLimit(typeSize.isAccessibilitySize ? 4 : 1)
                    if !e.detail.isEmpty { Text(e.detail).font(.caption).foregroundStyle(Theme.dim) }
                }
                Spacer(minLength: 4)
                if let git, let m = worktreeMark(status: git, path: e.path, isDir: e.isDir) {
                    GitMark(mark: m).accessibilityIdentifier("files.mark.\(e.name)")
                }
            }
        } icon: { Image(systemName: e.icon).foregroundStyle(e.isDir ? Theme.accent : .secondary) }
    }

    @ViewBuilder private func actions(_ e: FileEntry) -> some View {
        Button("Delete", role: .destructive) { Task { await run { try await controller.files?.remove(path: e.path) } } }
        Button("Rename") { prompt = .rename(e) }.tint(.gray)
    }

    private func load() async {
        loading = true
        defer { loading = false }
        do {
            entries = try await controller.files?.list(dir: path) ?? []
            error = nil
        } catch { self.error = TerminalController.describe(error) }
    }

    private func run(_ op: () async throws -> Void) async {
        do { try await op(); await load() } catch { self.error = TerminalController.describe(error) }
    }

    private func apply(_ p: Prompt, _ name: String) async {
        let name = name.trimmingCharacters(in: .whitespaces)
        guard !name.isEmpty, !name.contains("/") else { return }
        switch p {
        case .newFolder: await run { try await controller.files?.mkdir(path: pathJoin(dir: path, name: name)) }
        case .rename(let e): await run { try await controller.files?.rename(from: e.path, to: pathJoin(dir: path, name: name)) }
        }
    }

    private func upload(_ result: Result<[URL], Error>) async {
        guard case .success(let urls) = result else { return }
        for url in urls {
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            await run {
                let data = try Data(contentsOf: url)
                try await controller.files?.write(path: pathJoin(dir: path, name: url.lastPathComponent), data: data)
            }
        }
    }

    private func quickLook(_ e: FileEntry) async {
        do {
            guard let data = try await controller.files?.read(path: e.path) else { return }
            let url = FileManager.default.temporaryDirectory.appendingPathComponent(e.name)
            try data.write(to: url)
            preview = url
        } catch { self.error = TerminalController.describe(error) }
    }
}

private struct PromptField: View {
    let prompt: FolderScreen.Prompt
    let done: (String) -> Void
    @State private var text = ""

    var body: some View {
        TextField("Name", text: $text)
            .textInputAutocapitalization(.never).autocorrectionDisabled()
            .onAppear { if case .rename(let e) = prompt { text = e.name } }
        Button("Cancel", role: .cancel) {}
        Button("OK") { done(text) }
    }
}

/// Plain-text editor over SFTP. Saves atomically; refuses to clobber a file changed on the host
/// since it was opened unless asked.
struct EditorScreen: View {
    let controller: FilesController
    let entry: FileEntry
    @State private var text = ""
    @State private var original = ""
    @State private var openedModified: UInt32?
    /// The file the editor really opened (symlinks followed): saves go there, and only while
    /// the path still leads there, so a link re-pointed mid-edit can't redirect the save.
    @State private var openedTarget: String?
    @State private var state: LoadState = .loading
    @State private var saving = false
    @State private var conflict = false
    @State private var error: String?

    enum LoadState: Equatable { case loading, text, binary, failed(String) }

    var body: some View {
        Group {
            switch state {
            case .loading: ProgressView()
            case .failed(let why): ContentUnavailableView("Can't open", systemImage: "doc.questionmark", description: Text(why))
            case .binary:
                ContentUnavailableView("Not a text file", systemImage: "doc",
                                       description: Text("Long-press it in the folder and use Quick Look."))
            case .text:
                TextEditor(text: $text)
                    .accessibilityIdentifier("editor")
                    .font(.system(.footnote, design: .monospaced))
                    .autocorrectionDisabled().textInputAutocapitalization(.never)
                    .scrollContentBackground(.hidden)
                    .background(Color(TerminalGridView.background))
            }
        }
        .navigationTitle(entry.name + (text != original ? " •" : ""))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if state == .text {
                ToolbarItem(placement: .confirmationAction) {
                    Button(saving ? "Saving…" : "Save") { Task { await save(force: false) } }
                        .disabled(text == original || saving)
                        .accessibilityIdentifier("editor.save")
                }
            }
        }
        .alert("Changed on the host", isPresented: $conflict) {
            Button("Overwrite", role: .destructive) { Task { await save(force: true) } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("\(entry.name) was modified after you opened it.") }
        .alert("Save failed", isPresented: Binding(get: { error != nil }, set: { if !$0 { error = nil } })) {
            Button("OK") {}
        } message: { Text(error ?? "") }
        .task { await load() }
    }

    private func load() async {
        do {
            guard let files = controller.files else { return }
            // Resolve first and read that file, so what is shown is what a save would replace.
            let target = (try? await files.realPath(path: entry.path)) ?? entry.path
            let data = try await files.read(path: target)
            openedModified = try? await files.stat(path: target).modified
            openedTarget = target
            if let s = String(data: data, encoding: .utf8), !data.contains(0) {
                text = s; original = s; state = .text
            } else {
                state = .binary
            }
        } catch {
            state = .failed(TerminalController.describe(error))
        }
    }

    private func save(force: Bool) async {
        guard let files = controller.files else {
            error = "Not connected to \(controller.host.name). Go back and open the file again."
            return
        }
        saving = true
        defer { saving = false }
        do {
            if !force, let opened = openedModified, let now = try? await files.stat(path: entry.path).modified, now != opened {
                conflict = true
                return
            }
            try await files.writeOpened(path: entry.path, opened: openedTarget ?? entry.path, data: Data(text.utf8))
            original = text
            openedModified = try? await files.stat(path: entry.path).modified
        } catch {
            self.error = TerminalController.describe(error)
        }
    }
}
