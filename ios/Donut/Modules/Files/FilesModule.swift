import SwiftUI

/// Files (#75): herdr-app's Files mod on the phone. The focused pane's folder over SFTP
/// (`WorkingFolder`: the focused terminal's cwd, else its space's folder, else home), with git
/// marks beside changed files and folders. A folder opens the full browser there, a file the
/// editor: browsing, upload, rename, delete and editing are the existing SFTP screens.
struct FilesModule: View {
    let ctx: ModuleContext
    @Environment(HostConnections.self) private var connections
    @State private var entries: [FileEntry] = []
    @State private var listError: String?
    @State private var listed: String?

    private var working: WorkingFolder { WorkingFolder.of(ctx.host.id) }
    private var worktree: WorktreeController { WorktreeController.of(ctx.host.id) }
    private var files: FilesController { connections.files(for: ctx.host) }
    private var showHidden: Bool { ctx.setting("hidden") == "true" }

    private var home: String? {
        if case .ready(let home) = files.phase { return home }
        return nil
    }

    /// The folder shown: the working folder, else the SFTP home.
    private var folder: String? { working.current ?? home }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                WorkingFolderPicker(working: working, fallback: home, id: "files")
                Spacer()
                if let s = worktree.status, s.root != nil, s.folder == folder, !s.branch.isEmpty {
                    Label(FolderScreen.shown(s.branch), systemImage: "arrow.triangle.branch")
                        .font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
                        .accessibilityIdentifier("files.branch")
                }
            }
            if !ctx.status.available { ModuleAvailability(ctx: ctx) }
            switch files.phase {
            case .connecting:
                ProgressView("Opening files…").frame(maxWidth: .infinity)
            case .failed(let why):
                Text(why).font(.footnote).foregroundStyle(Theme.danger)
                Button("Retry") { Task { await files.start() } }
            case .ready:
                listing
            }
        }
        .padding()
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("module.files")
        .task { await ctx.hub.startIfNeeded() }
        .task(id: ctx.hub.agents.map(\.address)) { await working.refresh(ctx.hub) }
        .task(id: TaskKey(folder: folder, ready: home != nil)) { await follow() }
    }

    @ViewBuilder private var listing: some View {
        if let folder {
            if let listError { Text(listError).font(.footnote).foregroundStyle(Theme.danger) }
            let shown = showHidden ? entries : entries.filter { !$0.name.hasPrefix(".") }
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(shown) { e in
                    NavigationLink {
                        if e.isDir {
                            FolderScreen(controller: files, path: e.path, git: marks, showHidden: showHidden)
                        } else {
                            EditorScreen(controller: files, entry: e)
                        }
                    } label: { row(e) }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("files.entry.\(e.name)")
                    Divider()
                }
            }
            if shown.isEmpty && listed == folder && listError == nil {
                Text("Empty folder").font(.footnote).foregroundStyle(Theme.dim)
            }
            NavigationLink {
                FolderScreen(controller: files, path: folder, git: marks, showHidden: showHidden)
            } label: { Label("Open the file browser", systemImage: "folder") }
                .accessibilityIdentifier("module.files.browser")
        }
    }

    /// The git status, when it is of the folder shown (marks from another folder would mislead).
    private var marks: WorktreeStatus? {
        guard let s = worktree.status, s.folder == folder, s.root != nil else { return nil }
        return s
    }

    private func row(_ e: FileEntry) -> some View {
        HStack(spacing: 10) {
            Image(systemName: e.icon).foregroundStyle(e.isDir ? Theme.accent : .secondary).frame(width: 22)
            Text(FolderScreen.shown(e.name)).lineLimit(1).truncationMode(.middle)
            Spacer(minLength: 4)
            if let s = marks, let m = worktreeMark(status: s, path: e.path, isDir: e.isDir) {
                GitMark(mark: m).accessibilityIdentifier("files.mark.\(e.name)")
            }
            Image(systemName: "chevron.right").font(.caption2).foregroundStyle(Theme.dim)
        }
        .padding(.vertical, 8)
        .contentShape(Rectangle())
    }

    private struct TaskKey: Equatable {
        let folder: String?
        let ready: Bool
    }

    /// List the folder, then keep its git marks fresh while it is shown (herdr-app's 10 s).
    private func follow() async {
        await files.start()
        guard let folder else { return }
        await list(folder)
        while !Task.isCancelled {
            await worktree.load(files, folder: folder)
            try? await Task.sleep(for: .seconds(10))
            if Task.isCancelled { return }
            await list(folder)
        }
    }

    private func list(_ folder: String) async {
        do {
            let e = try await files.files?.list(dir: folder) ?? []
            guard !Task.isCancelled else { return }
            entries = e
            listError = nil
        } catch {
            if !Task.isCancelled { listError = TerminalController.describe(error); entries = [] }
        }
        listed = folder
    }
}
