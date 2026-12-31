import SwiftUI

/// GitHub (#76), from herdr-app's github mod: open pull requests and issues that involve you
/// (Mine) or sit in the watched repos (Watched), a search (text, a repo, or `repo#12` to open a
/// PR), PR rows with state, checks, review, branch, +/- and age, a PR's details, and Send to agent.
/// Everything comes from the host's own `gh` login over SSH (`SshSession.githubSearch`); the token
/// never leaves the host. Settings: `show` (PRs, issues or both) and `watch` (the watched repos).
struct WorkGithubModule: View {
    let ctx: ModuleContext

    var body: some View {
        if ctx.status.available {
            GithubPanel(ctx: ctx)
        } else {
            WorkUnavailable(ctx: ctx, detail: "Pull requests and issues, through the host's gh login.")
        }
    }
}

private struct GithubPanel: View {
    let ctx: ModuleContext
    @State private var model: GithubModel
    @State private var field = ""
    @State private var sending: WorkSendItem?
    @State private var opened: GhRef?
    @Environment(\.openURL) private var openURL

    init(ctx: ModuleContext) {
        self.ctx = ctx
        _model = State(initialValue: GithubModel.of(ctx.host.id))
    }

    private var watched: [String] { workList(value: ctx.setting("watch")) }
    private var show: String { ctx.setting("show") }
    private var session: SshSession? { ctx.modules.session }
    /// Reload when any of these change (or the connection comes up).
    private var loadKey: String { "\(model.view)|\(model.kind)|\(model.query)|\(ctx.setting("watch"))|\(ctx.hub.phase)" }

    var body: some View {
        VStack(spacing: 0) {
            controls
            Divider()
            list
        }
        .task(id: loadKey) {
            fixKind()
            await model.load(session, watched: watched)
        }
        .task {
            // The mod's poll: every 15 s, reload a list older than three minutes.
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(15))
                if model.due { await model.load(session, watched: watched) }
            }
        }
        .sheet(item: $sending) { item in SendToAgentSheet(item: item, hostId: ctx.host.id, hub: ctx.hub) }
        .sheet(item: $opened) { ref in
            NavigationStack {
                GithubPrDetail(ref: ref, session: session) { item in
                    // Close the details first: one sheet at a time.
                    opened = nil
                    Task { try? await Task.sleep(for: .milliseconds(450)); sending = item }
                }
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { opened = nil } } }
            }
        }
    }

    /// The `show` setting limits the kinds.
    private func fixKind() {
        if show == "prs" { model.kind = .pr } else if show == "issues" { model.kind = .issue }
    }

    private var controls: some View {
        VStack(spacing: 8) {
            HStack {
                Picker("View", selection: $model.view) {
                    Text("Mine").tag(GhView.mine)
                    Text("Watched").tag(GhView.watched)
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("github.view")
                if show == "both" {
                    Picker("Kind", selection: $model.kind) {
                        Text("PRs").tag(GhKind.pr)
                        Text("Issues").tag(GhKind.issue)
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("github.kind")
                }
            }
            HStack {
                Image(systemName: "magnifyingglass").foregroundStyle(Theme.dim)
                TextField("repo, repo#123, or text…", text: $field)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.search)
                    .onSubmit(submit)
                    .accessibilityIdentifier("github.search")
                if !field.isEmpty || !model.query.isEmpty {
                    Button { field = ""; model.query = "" } label: { Image(systemName: "xmark.circle.fill") }
                        .foregroundStyle(Theme.dim)
                        .accessibilityLabel("Clear search")
                }
                if model.loading {
                    ProgressView().controlSize(.small)
                } else {
                    Button { Task { await model.load(session, watched: watched) } } label: { Image(systemName: "arrow.clockwise") }
                        .accessibilityLabel("Refresh")
                        .accessibilityIdentifier("github.refresh")
                }
            }
            if let w = model.warning {
                Label(w, systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(.orange).lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.horizontal).padding(.vertical, 8)
    }

    /// `repo#12` opens that PR (or the issue's page); anything else is a search.
    private func submit() {
        let q = field.trimmingCharacters(in: .whitespaces)
        if let ref = githubRef(query: q, watched: watched) {
            if model.kind == .issue {
                Work.open("https://github.com/\(ref.repo)/issues/\(ref.number)", with: openURL)
            } else {
                opened = ref
            }
            return
        }
        model.query = q
    }

    @ViewBuilder private var list: some View {
        if let p = model.problem {
            ScrollView { WorkProblemView(problem: p, tool: "gh") { Task { await model.load(session, watched: watched) } } }
        } else if model.kind == .pr ? model.prs.isEmpty : model.issues.isEmpty {
            VStack {
                Text(model.loading || model.loadedAt == nil ? "Loading…" : model.kind == .pr ? "No open pull requests." : "No open issues.")
                    .foregroundStyle(Theme.dim).padding()
                    .accessibilityIdentifier("github.empty")
                Spacer()
            }
        } else {
            List {
                if model.kind == .pr {
                    ForEach(model.prs, id: \.line) { pr in
                        GithubPrRow(pr: pr) { sending = WorkSendItem(key: "\(pr.repo)#\(pr.number)", summary: pr.title, line: pr.line) }
                            .contentShape(Rectangle())
                            .onTapGesture { opened = GhRef(repo: pr.repo, number: pr.number) }
                    }
                } else {
                    ForEach(model.issues, id: \.line) { i in
                        GithubIssueRow(issue: i) { sending = WorkSendItem(key: "\(i.repo)#\(i.number)", summary: i.title, line: i.line) }
                            .contentShape(Rectangle())
                            .onTapGesture { Work.open(i.url, with: openURL) }
                    }
                }
                let count = model.kind == .pr ? model.prs.count : model.issues.count
                if model.total > UInt32(count) {
                    Text("Showing \(count) of \(model.total). Search to narrow it down.").font(.caption).foregroundStyle(Theme.dim)
                }
            }
            .listStyle(.plain)
            .refreshable { await model.load(session, watched: watched) }
            .accessibilityIdentifier("github.list")
        }
    }
}

extension GhRef: Identifiable {
    public var id: String { "\(repo)#\(number)" }
}

enum GithubLook {
    static func color(_ pr: GhPr) -> Color {
        switch pr.state {
        case .merged: WorkColor.purple
        case .closed: WorkColor.red
        case .draft: WorkColor.grey
        case .open:
            switch pr.review {
            case .approved: WorkColor.green
            case .changesRequested: WorkColor.red
            default: WorkColor.blue
            }
        }
    }

    static func checks(_ c: GhChecks?) -> (String, Color, String)? {
        switch c {
        case .passing: ("checkmark", WorkColor.green, "checks passing")
        case .failing: ("xmark", WorkColor.red, "checks failing")
        case .pending: ("circle.fill", WorkColor.yellow, "checks pending")
        case nil: nil
        }
    }

    static func color(_ i: GhIssue) -> Color {
        switch i.state {
        case .open: WorkColor.green
        case .closed: WorkColor.purple
        case .notPlanned: WorkColor.grey
        }
    }

    static func label(_ hex: String?) -> Color {
        guard let hex, hex.count == 6, let v = UInt32(hex, radix: 16) else { return WorkColor.grey }
        return Color(red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255)
    }
}

/// A PR row: the state bar, repo · #number · age · checks, the title, and author · branch · +/-.
struct GithubPrRow: View {
    let pr: GhPr
    let send: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            RoundedRectangle(cornerRadius: 2).fill(GithubLook.color(pr)).frame(width: 3)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(pr.repo.split(separator: "/").last.map(String.init) ?? pr.repo).foregroundStyle(Theme.dim).lineLimit(1)
                    Text("#\(pr.number)").foregroundStyle(Theme.accent).fontWeight(.semibold)
                    Spacer(minLength: 4)
                    Text(Work.age(pr.updatedMs)).foregroundStyle(Theme.dim)
                    if let c = GithubLook.checks(pr.checks) {
                        Image(systemName: c.0).foregroundStyle(c.1).font(.caption2).accessibilityLabel(c.2)
                    }
                    WorkChip(text: pr.stateLabel, color: GithubLook.color(pr))
                }
                .font(.caption)
                Text(pr.title).font(.subheadline)
                HStack(spacing: 6) {
                    Text(pr.author)
                    if !pr.branch.isEmpty { Text(pr.branch).font(Theme.monoSmall).lineLimit(1).truncationMode(.middle) }
                    Text("+\(pr.additions)").foregroundStyle(WorkColor.green)
                    Text("−\(pr.deletions)").foregroundStyle(WorkColor.red)
                }
                .font(.caption2).foregroundStyle(Theme.dim)
            }
            Button(action: send) { Image(systemName: "paperplane") }
                .buttonStyle(.borderless)
                .accessibilityLabel("Send to agent")
                .accessibilityIdentifier("github.send.\(pr.repo)#\(pr.number)")
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("github.pr.\(pr.repo)#\(pr.number)")
    }
}

/// An issue row: the state bar, repo · #number · age · comments, the title, author → assignees and labels.
struct GithubIssueRow: View {
    let issue: GhIssue
    let send: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            RoundedRectangle(cornerRadius: 2).fill(GithubLook.color(issue)).frame(width: 3)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(issue.repo.split(separator: "/").last.map(String.init) ?? issue.repo).foregroundStyle(Theme.dim).lineLimit(1)
                    Text("#\(issue.number)").foregroundStyle(Theme.accent).fontWeight(.semibold)
                    Spacer(minLength: 4)
                    Text(Work.age(issue.updatedMs)).foregroundStyle(Theme.dim)
                    if issue.comments > 0 { Label("\(issue.comments)", systemImage: "bubble.left").foregroundStyle(Theme.dim) }
                    if issue.state != .open { WorkChip(text: issue.stateLabel, color: GithubLook.color(issue)) }
                }
                .font(.caption)
                Text(issue.title).font(.subheadline)
                HStack(spacing: 6) {
                    Text(issue.author)
                    if !issue.assignees.isEmpty { Text("→ " + issue.assignees.joined(separator: ", ")) }
                    ForEach(issue.labels, id: \.name) { l in WorkChip(text: l.name, color: GithubLook.label(l.color)) }
                }
                .font(.caption2).foregroundStyle(Theme.dim)
            }
            Button(action: send) { Image(systemName: "paperplane") }
                .buttonStyle(.borderless)
                .accessibilityLabel("Send to agent")
                .accessibilityIdentifier("github.send.\(issue.repo)#\(issue.number)")
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("github.issue.\(issue.repo)#\(issue.number)")
    }
}
