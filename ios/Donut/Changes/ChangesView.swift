import SwiftUI

/// What an agent changed: the files its Claude session edited (newest first), each opening its
/// uncommitted `git diff`. Read-only by design: nothing here commits, stages or reverts.
struct ChangesView: View {
    let hub: HubController
    let agent: AgentRow
    @State private var changes: AgentChanges?
    @State private var error: String?

    var body: some View {
        List {
            if let error { Text(error).font(.footnote).foregroundStyle(Theme.dim) }
            if let changes {
                if changes.files.isEmpty {
                    Text("No file edits in this session yet.").foregroundStyle(Theme.dim)
                }
                Section {
                    ForEach(changes.files, id: \.path) { f in
                        NavigationLink { DiffView(hub: hub, file: f) } label: { FileRow(file: f) }
                    }
                } footer: {
                    if changes.truncated { Text("Only the recent part of the session was read; older edits may be missing.") }
                }
            } else if error == nil {
                ProgressView()
            }
        }
        .navigationTitle("Changes · \(agent.name)")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await load() }
        .task { await load() }
    }

    private func load() async {
        guard let h = hub.hub else { error = "Not connected."; return }
        do { changes = try await h.changes(address: agent.address); error = nil }
        catch { self.error = TerminalController.describe(error) }
    }
}

private struct FileRow: View {
    let file: EditedFile

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(name).font(Theme.mono).lineLimit(1)
            Text(detail).font(.caption).foregroundStyle(Theme.dim).lineLimit(1).truncationMode(.head)
        }
    }

    private var name: String { file.display.split(separator: "/").last.map(String.init) ?? file.display }

    private var detail: String {
        var s = file.display
        s += " · \(file.edits) edit\(file.edits == 1 ? "" : "s") · \(file.lastTool)"
        return s
    }
}

/// One file's diff: hunks of numbered, syntax-coloured lines. Long lines scroll sideways. Opened
/// from an agent's edits (`init(hub:file:)`) or from the Changes module's folder (#75).
struct DiffView: View {
    let title: String
    let subtitle: String
    let fetch: () async throws -> FileDiff
    @State private var diff: FileDiff?
    @State private var error: String?

    init(title: String, subtitle: String, fetch: @escaping () async throws -> FileDiff) {
        self.title = title
        self.subtitle = subtitle
        self.fetch = fetch
    }

    init(hub: HubController, file: EditedFile) {
        self.init(title: file.display.split(separator: "/").last.map(String.init) ?? file.display, subtitle: file.display) {
            guard let h = hub.hub else { throw DonutError.Network(detail: "Not connected.") }
            return try await h.fileDiff(path: file.path)
        }
    }

    var body: some View {
        ScrollView([.vertical, .horizontal]) {
            LazyVStack(alignment: .leading, spacing: 0) {
                if let error { Text(error).font(.footnote).foregroundStyle(Theme.dim).padding() }
                if let diff {
                    header(diff)
                    // Ids carry the hunk: a LazyVStack flattens nested ForEachs, and a line offset
                    // repeated in a later hunk drew as a blank line.
                    ForEach(Array(diff.hunks.enumerated()), id: \.offset) { hi, h in
                        Text(h.header).font(Theme.monoSmall).foregroundStyle(.cyan)
                            .padding(.horizontal, 8).padding(.vertical, 4)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.cyan.opacity(0.08))
                        ForEach(Array(h.lines.enumerated()).map { ("\(hi).\($0.offset)", $0.element) }, id: \.0) { _, l in DiffLineView(line: l) }
                    }
                } else if error == nil {
                    ProgressView().padding()
                }
            }
        }
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await load() }
        .task { await load() }
    }

    @ViewBuilder private func header(_ d: FileDiff) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(subtitle).font(Theme.monoSmall).foregroundStyle(Theme.dim).textSelection(.enabled)
            HStack(spacing: 10) {
                Text(Self.status(d.status)).font(.caption.bold())
                if d.added > 0 { Text("+\(d.added)").foregroundStyle(.green).font(Theme.monoSmall) }
                if d.removed > 0 { Text("−\(d.removed)").foregroundStyle(.red).font(Theme.monoSmall) }
                if d.binary { Text("binary").font(.caption).foregroundStyle(Theme.dim) }
                if d.truncated { Text("cut short").font(.caption).foregroundStyle(.orange) }
            }
            if let n = d.note { Text(n).font(.caption).foregroundStyle(Theme.dim) }
        }
        .padding(8)
    }

    static func status(_ s: DiffStatus) -> String {
        switch s {
        case .modified: "Modified"
        case .added: "New file"
        case .deleted: "Deleted"
        case .renamed: "Renamed"
        case .unchanged: "No uncommitted changes"
        case .unavailable: "No diff"
        }
    }

    private func load() async {
        do { diff = try await fetch(); error = nil }
        catch { self.error = TerminalController.describe(error) }
    }
}

private struct DiffLineView: View {
    let line: DiffLine

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            Text(Self.num(line.oldLine)).frame(width: 40, alignment: .trailing)
            Text(Self.num(line.newLine)).frame(width: 40, alignment: .trailing)
            Text(marker).frame(width: 16)
            Text(Self.colored(line.spans)).fixedSize(horizontal: true, vertical: false)
        }
        .font(Theme.monoSmall)
        .foregroundStyle(Theme.dim)
        .padding(.trailing, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(background)
        .textSelection(.enabled)
    }

    private var marker: String {
        switch line.kind {
        case .added: "+"
        case .removed: "−"
        case .context, .noNewline: " "
        }
    }

    private var background: Color {
        switch line.kind {
        case .added: .green.opacity(0.14)
        case .removed: .red.opacity(0.14)
        case .context, .noNewline: .clear
        }
    }

    static func num(_ n: UInt32?) -> String { n.map(String.init) ?? "" }

    /// Plain text only: spans become colours, never links or markdown.
    static func colored(_ spans: [SyntaxSpan]) -> AttributedString {
        var out = AttributedString()
        for s in spans {
            var a = AttributedString(s.text)
            a.foregroundColor = switch s.kind {
            case .plain: .primary
            case .keyword: .purple
            case .str: .orange
            case .comment: .secondary
            case .number: .blue
            }
            out += a
        }
        return out
    }
}
