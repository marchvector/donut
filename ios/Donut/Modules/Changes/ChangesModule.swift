import SwiftUI

/// Changes (#75): herdr-app's Changes mod on the phone. The git working tree of the focused
/// pane's folder (`WorkingFolder`): changed files with their line counts, each opening its diff,
/// and a commit box (`git add -A` then `git commit`, after asking). The older per-agent view,
/// the files an agent's Claude session edited, stays one tap away under Agent edits.
struct ChangesModule: View {
    let ctx: ModuleContext
    @Environment(HostConnections.self) private var connections
    @State private var mode = Mode.folder
    @State private var message = ""
    @State private var confirming = false

    enum Mode: String { case folder, agents }

    private var working: WorkingFolder { WorkingFolder.of(ctx.host.id) }
    private var worktree: WorktreeController { WorktreeController.of(ctx.host.id) }
    private var files: FilesController { connections.files(for: ctx.host) }
    private var home: String? {
        if case .ready(let home) = files.phase { return home }
        return nil
    }
    private var folder: String? { working.current ?? home }
    /// The status, when it is of the folder shown.
    private var status: WorktreeStatus? { worktree.status(of: folder) }
    private var transcriptAgents: [AgentRow] { ctx.hub.agents.filter(\.hasTranscript) }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if !transcriptAgents.isEmpty {
                Picker("Show", selection: $mode) {
                    Text("Folder").tag(Mode.folder)
                    Text("Agent edits").tag(Mode.agents)
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("changes.mode")
            }
            if mode == .agents && !transcriptAgents.isEmpty {
                agentEdits
            } else {
                folderChanges
            }
        }
        .padding()
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("module.changes")
        .task { await ctx.hub.startIfNeeded() }
        .task(id: ctx.hub.agents.map(\.address)) { await working.refresh(ctx.hub) }
        .task(id: Key(folder: folder, available: ctx.status.available)) { await follow() }
    }

    // MARK: the folder

    @ViewBuilder private var folderChanges: some View {
        HStack {
            WorkingFolderPicker(working: working, fallback: home, id: "changes")
            Spacer()
            if worktree.loading { ProgressView().controlSize(.small) }
        }
        if !ctx.status.available {
            ModuleAvailability(ctx: ctx)
        } else if case .failed(let why) = files.phase {
            Text(why).font(.footnote).foregroundStyle(Theme.danger)
            Button("Retry") { Task { await files.start() } }
        } else if let s = status {
            if let p = s.problem {
                Label(p, systemImage: "info.circle").font(.footnote).foregroundStyle(Theme.dim)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("changes.problem")
            } else {
                summary(s)
                fileList(s)
                commitBox(s)
            }
        } else if let e = worktree.error {
            Text(e).font(.footnote).foregroundStyle(Theme.danger)
        } else {
            ProgressView("Loading changes…").frame(maxWidth: .infinity)
        }
    }

    private func summary(_ s: WorktreeStatus) -> some View {
        HStack(spacing: 8) {
            Label(FolderScreen.shown(s.branch.isEmpty ? "no commits yet" : s.branch), systemImage: "arrow.triangle.branch")
                .lineLimit(1)
            Text("\(s.files.count) file\(s.files.count == 1 ? "" : "s")")
                .accessibilityIdentifier("changes.count")
            Spacer()
            if s.added > 0 { Text("+\(s.added)").foregroundStyle(.green) }
            if s.removed > 0 { Text("−\(s.removed)").foregroundStyle(.red) }
        }
        .font(.caption.monospaced())
        .foregroundStyle(Theme.dim)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("changes.summary")
    }

    @ViewBuilder private func fileList(_ s: WorktreeStatus) -> some View {
        if s.files.isEmpty {
            Text("No uncommitted changes").font(.footnote).foregroundStyle(Theme.dim)
                .accessibilityIdentifier("changes.clean")
        }
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(s.files, id: \.path) { f in
                if f.diffable, let root = s.root {
                    NavigationLink {
                        DiffView(title: (f.display as NSString).lastPathComponent, subtitle: f.display) {
                            try await worktree.diff(files, root: root, path: f.path)
                        }
                    } label: { row(f, chevron: true) }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("changes.file.\(f.path)")
                } else {
                    row(f, chevron: false).accessibilityIdentifier("changes.file.\(f.path)")
                }
                Divider()
            }
        }
        if s.truncated {
            Text("Showing the first \(s.files.count) changed files").font(.caption).foregroundStyle(Theme.dim)
        }
    }

    private func row(_ f: ChangedFile, chevron: Bool) -> some View {
        let dir = (f.display as NSString).deletingLastPathComponent
        return HStack(spacing: 8) {
            GitMark(mark: f.kind.letter).frame(width: 16)
            HStack(spacing: 0) {
                if !dir.isEmpty { Text(dir + "/").foregroundStyle(Theme.dim).lineLimit(1).truncationMode(.head) }
                Text((f.display as NSString).lastPathComponent).lineLimit(1).layoutPriority(1)
            }
            .font(.callout)
            Spacer(minLength: 4)
            if f.untracked { Text("new").font(.caption2).foregroundStyle(Theme.dim) }
            if f.binary { Text("binary").font(.caption2).foregroundStyle(Theme.dim) }
            if f.added > 0 { Text("+\(f.added)").font(.caption.monospaced()).foregroundStyle(.green) }
            if f.removed > 0 { Text("−\(f.removed)").font(.caption.monospaced()).foregroundStyle(.red) }
            if chevron { Image(systemName: "chevron.right").font(.caption2).foregroundStyle(Theme.dim) }
        }
        .padding(.vertical, 8)
        .contentShape(Rectangle())
    }

    @ViewBuilder private func commitBox(_ s: WorktreeStatus) -> some View {
        let ready = !message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !s.files.isEmpty && !worktree.committing
        VStack(alignment: .leading, spacing: 8) {
            TextField("Commit message", text: $message, axis: .vertical)
                .lineLimit(1...5)
                .textFieldStyle(.roundedBorder)
                .accessibilityIdentifier("changes.message")
            Button {
                confirming = true
            } label: {
                Label(worktree.committing ? "Committing…" : "Commit", systemImage: "checkmark.circle")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .disabled(!ready)
            .accessibilityIdentifier("changes.commit")
            if let o = worktree.outcome, worktree.outcomeRoot == s.root {
                Label(o.ok ? "Committed \(o.hash ?? "")" : "Commit failed", systemImage: o.ok ? "checkmark.seal" : "xmark.octagon")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(o.ok ? Color.green : Theme.danger)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("changes.result")
                if !o.output.isEmpty {
                    Text(o.output).font(Theme.monoSmall).foregroundStyle(Theme.dim).textSelection(.enabled)
                        .accessibilityIdentifier("changes.output")
                }
            }
        }
        .padding(.top, 6)
        .confirmationDialog(confirmTitle(s), isPresented: $confirming, titleVisibility: .visible) {
            Button("Commit \(s.files.count) file\(s.files.count == 1 ? "" : "s")") {
                guard let root = s.root else { return }
                let m = message, folder = s.folder
                Task { if await worktree.commit(files, root: root, folder: folder, message: m) { message = "" } }
            }
            .accessibilityIdentifier("changes.confirm")
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Stages everything in \(FolderScreen.shown((s.root.map { ($0 as NSString).lastPathComponent }) ?? "the repository")) (git add -A) and commits it on \(FolderScreen.shown(s.branch.isEmpty ? "a new branch" : s.branch)).")
        }
    }

    private func confirmTitle(_ s: WorktreeStatus) -> String {
        "Commit all \(s.files.count) change\(s.files.count == 1 ? "" : "s")?"
    }

    // MARK: agent edits (the older per-agent Changes view)

    private var agentEdits: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(transcriptAgents, id: \.address) { a in
                NavigationLink { ChangesView(hub: ctx.hub, agent: a) } label: {
                    HStack {
                        Image(systemName: "person.crop.circle").foregroundStyle(Theme.accent)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(a.name).lineLimit(1)
                            if let cwd = a.cwd { Text(FolderScreen.shown(cwd)).font(.caption).foregroundStyle(Theme.dim).lineLimit(1).truncationMode(.head) }
                        }
                        Spacer()
                        Image(systemName: "chevron.right").font(.caption2).foregroundStyle(Theme.dim)
                    }
                    .padding(.vertical, 8)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("changes.agent.\(a.name)")
                Divider()
            }
        }
    }

    // MARK: loading

    private struct Key: Equatable {
        let folder: String?
        let available: Bool
    }

    /// Load the folder's status, then refresh it every 10 s while shown (herdr-app's poll).
    private func follow() async {
        guard ctx.status.available else { return }
        await files.start()
        while !Task.isCancelled {
            guard let folder else { return }
            await worktree.load(files, folder: folder)
            try? await Task.sleep(for: .seconds(10))
        }
    }
}
