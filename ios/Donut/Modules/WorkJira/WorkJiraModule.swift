import SwiftUI

/// Jira (#77), from herdr-app's github mod (jira-panel.js): your open issues (Mine), the open
/// sprint (Sprint, limited to the `projects` setting's keys when it has any) or everything open
/// (All), grouped by status in working order; search by key, text or JQL; tap an issue to open it,
/// ➤ to send it to an agent. Read-only, through the host's `twg` and its own login
/// (`SshSession.jiraIssues`). Settings: `scope` (the view it opens on) and `projects`.
struct WorkJiraModule: View {
    let ctx: ModuleContext

    var body: some View {
        if ctx.status.available {
            JiraPanel(ctx: ctx)
        } else {
            WorkUnavailable(ctx: ctx, detail: "Your Jira issues and the sprint, through the host's twg login.")
        }
    }
}

private struct JiraPanel: View {
    let ctx: ModuleContext
    @State private var model: JiraModel
    @State private var field = ""
    @State private var sending: WorkSendItem?
    @State private var folded: Set<String> = []
    @Environment(\.openURL) private var openURL

    init(ctx: ModuleContext) {
        self.ctx = ctx
        _model = State(initialValue: JiraModel.of(ctx.host.id, scope: ctx.setting("scope")))
    }

    private var projects: [String] { workList(value: ctx.setting("projects")) }
    private var session: SshSession? { ctx.modules.session }
    private var loadKey: String { "\(model.view)|\(model.query)|\(ctx.setting("projects"))|\(ctx.hub.phase)" }

    var body: some View {
        VStack(spacing: 0) {
            controls
            Divider()
            list
        }
        .task(id: loadKey) { await model.load(session, projects: projects) }
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(15))
                if model.due { await model.load(session, projects: projects) }
            }
        }
        .sheet(item: $sending) { item in SendToAgentSheet(item: item, hostId: ctx.host.id, hub: ctx.hub) }
    }

    private var controls: some View {
        VStack(spacing: 8) {
            Picker("View", selection: $model.view) {
                Text("Mine").tag(JiraView.mine)
                Text("Sprint").tag(JiraView.sprint)
                Text("All").tag(JiraView.all)
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("jira.view")
            HStack {
                Image(systemName: "magnifyingglass").foregroundStyle(Theme.dim)
                TextField("ABC-123, text, or JQL…", text: $field)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.search)
                    .onSubmit { model.query = field.trimmingCharacters(in: .whitespaces) }
                    .accessibilityIdentifier("jira.search")
                if !field.isEmpty || !model.query.isEmpty {
                    Button { field = ""; model.query = "" } label: { Image(systemName: "xmark.circle.fill") }
                        .foregroundStyle(Theme.dim)
                        .accessibilityLabel("Clear search")
                }
                if model.loading {
                    ProgressView().controlSize(.small)
                } else {
                    Button { Task { await model.load(session, projects: projects) } } label: { Image(systemName: "arrow.clockwise") }
                        .accessibilityLabel("Refresh")
                        .accessibilityIdentifier("jira.refresh")
                }
            }
            if let w = model.warning {
                Label(w, systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(.orange).lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.horizontal).padding(.vertical, 8)
    }

    @ViewBuilder private var list: some View {
        if let p = model.problem {
            ScrollView { WorkProblemView(problem: p, tool: "twg") { Task { await model.load(session, projects: projects) } } }
        } else if model.groups.isEmpty {
            VStack {
                Text(model.loading || model.loadedAt == nil ? "Loading…" : "No issues.").foregroundStyle(Theme.dim).padding()
                    .accessibilityIdentifier("jira.empty")
                Spacer()
            }
        } else {
            List {
                ForEach(model.groups, id: \.name) { g in
                    Section {
                        if !folded.contains(g.name) {
                            ForEach(g.issues, id: \.key) { i in
                                JiraRow(issue: i, showAssignee: model.view != .mine) {
                                    sending = WorkSendItem(key: i.key, summary: i.summary, line: i.line)
                                }
                                .contentShape(Rectangle())
                                .onTapGesture { Work.open(i.url, with: openURL) }
                            }
                        }
                    } header: {
                        Button {
                            if folded.contains(g.name) { folded.remove(g.name) } else { folded.insert(g.name) }
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: folded.contains(g.name) ? "chevron.right" : "chevron.down").font(.caption2)
                                Circle().fill(JiraLook.color(g.tone)).frame(width: 8, height: 8)
                                Text(g.name.uppercased()).font(.caption.weight(.semibold))
                                Spacer()
                                Text("\(g.issues.count)").font(.caption.weight(.semibold)).foregroundStyle(Theme.dim)
                            }
                            // The whole header folds, not only its drawn parts (a plain button
                            // doesn't hit-test the Spacer).
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("jira.group.\(g.name)")
                    }
                }
                if model.more {
                    Text("Showing the first \(model.count). Search to narrow it down.").font(.caption).foregroundStyle(Theme.dim)
                }
            }
            .listStyle(.plain)
            .refreshable { await model.load(session, projects: projects) }
            .accessibilityIdentifier("jira.list")
        }
    }
}

enum JiraLook {
    static func color(_ t: JiraTone) -> Color {
        switch t {
        case .blocked: WorkColor.red
        case .review: WorkColor.purple
        case .done: WorkColor.green
        case .progress: WorkColor.blue
        case .todo: WorkColor.grey
        }
    }

    static func color(_ p: JiraPriority) -> Color {
        switch p {
        case .highest: WorkColor.red
        case .high: WorkColor.orange
        case .medium: WorkColor.yellow
        case .low: WorkColor.blue
        case .other: WorkColor.grey
        }
    }
}

/// An issue row: the status bar, type · key · age · priority, the summary, then who and the parent.
struct JiraRow: View {
    let issue: JiraIssue
    let showAssignee: Bool
    let send: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            RoundedRectangle(cornerRadius: 2).fill(JiraLook.color(issue.tone)).frame(width: 3)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    if !issue.issueType.isEmpty { Text(issue.issueType).foregroundStyle(Theme.dim) }
                    Text(issue.key).foregroundStyle(Theme.accent).fontWeight(.semibold)
                    Spacer(minLength: 4)
                    Text(Work.age(issue.updatedMs)).foregroundStyle(Theme.dim)
                    if !issue.priority.isEmpty { WorkChip(text: issue.priority, color: JiraLook.color(issue.priorityLevel)) }
                }
                .font(.caption)
                Text(issue.summary).font(.subheadline)
                if showAssignee || issue.parentKey != nil {
                    HStack(spacing: 6) {
                        if showAssignee { Text(issue.assignee ?? "Unassigned").lineLimit(1) }
                        if let p = issue.parentKey { Text("↑ \(p) \(issue.parentSummary ?? "")").lineLimit(1) }
                    }
                    .font(.caption2).foregroundStyle(Theme.dim)
                }
            }
            Button(action: send) { Image(systemName: "paperplane") }
                .buttonStyle(.borderless)
                .accessibilityLabel("Send to agent")
                .accessibilityIdentifier("jira.send.\(issue.key)")
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("jira.issue.\(issue.key)")
    }
}
