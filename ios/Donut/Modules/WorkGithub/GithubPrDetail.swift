import SwiftUI

/// One PR's details (#76): state, branch and size, reviews, requested reviewers, labels, the
/// description (plain text, cleaned in the core), checks, Open in browser and Send to agent.
struct GithubPrDetail: View {
    let ref: GhRef
    let session: SshSession?
    let send: (WorkSendItem) -> Void
    @State private var detail: GhPrDetail?
    @State private var problem: WorkProblem?
    @Environment(\.openURL) private var openURL

    var body: some View {
        Group {
            if let d = detail {
                content(d)
            } else if let p = problem {
                ScrollView { WorkProblemView(problem: p, tool: "gh") { Task { await load() } } }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationTitle("\(ref.repo.split(separator: "/").last.map(String.init) ?? ref.repo)#\(ref.number)")
        .navigationBarTitleDisplayMode(.inline)
        .task { await load() }
    }

    private func load() async {
        guard let session else { problem = .failed(detail: "Not connected to the host."); return }
        do {
            let r = try await session.githubPr(repo: ref.repo, number: ref.number)
            detail = r.detail
            problem = r.problem
        } catch {
            problem = .failed(detail: TerminalController.describe(error))
        }
    }

    private func content(_ d: GhPrDetail) -> some View {
        let pr = d.pr
        return List {
            Section {
                Text(pr.title).font(.headline).accessibilityIdentifier("github.detail.title")
                HStack(spacing: 6) {
                    WorkChip(text: pr.stateLabel, color: GithubLook.color(pr))
                    if let c = GithubLook.checks(pr.checks) {
                        Label(c.2, systemImage: c.0).foregroundStyle(c.1)
                    }
                }
                .font(.caption)
                LabeledContent("Author", value: pr.author)
                LabeledContent("Branch") { Text("\(pr.branch) → \(pr.base)").font(Theme.monoSmall) }
                LabeledContent("Changes") {
                    Text("\(d.changedFiles) files · ").foregroundStyle(Theme.dim)
                    + Text("+\(pr.additions)").foregroundStyle(WorkColor.green)
                    + Text(" −\(pr.deletions)").foregroundStyle(WorkColor.red)
                }
                if let c = d.createdMs { LabeledContent("Opened", value: "\(Work.age(c)) ago") }
                if d.comments > 0 { LabeledContent("Comments", value: "\(d.comments)") }
            }
            if !d.reviews.isEmpty || !d.requested.isEmpty {
                Section("Reviews") {
                    ForEach(d.reviews, id: \.author) { r in
                        HStack {
                            Text(r.author)
                            Spacer()
                            WorkChip(text: r.state.replacingOccurrences(of: "_", with: " ").capitalized, color: reviewColor(r.state))
                        }
                    }
                    if !d.requested.isEmpty {
                        LabeledContent("Requested", value: d.requested.joined(separator: ", "))
                            .accessibilityIdentifier("github.detail.requested")
                    }
                }
            }
            if !d.labels.isEmpty {
                Section("Labels") {
                    HStack { ForEach(d.labels, id: \.name) { l in WorkChip(text: l.name, color: GithubLook.label(l.color)) } }
                }
            }
            Section("Description") {
                Text(d.body.isEmpty ? "No description." : d.body).font(.callout).textSelection(.enabled)
                    .foregroundStyle(d.body.isEmpty ? AnyShapeStyle(Theme.dim) : AnyShapeStyle(.primary))
            }
            Section("Checks · \(d.checks.count)") {
                if d.checks.isEmpty { Text("No checks reported.").foregroundStyle(Theme.dim) }
                ForEach(d.checks, id: \.name) { c in
                    Button { Work.open(c.url, with: openURL) } label: {
                        HStack {
                            Image(systemName: checkGlyph(c.state)).foregroundStyle(checkColor(c.state))
                            Text(c.name).foregroundStyle(.primary)
                        }
                    }
                    .disabled(c.url == nil)
                }
            }
            Section {
                Button("Send to agent", systemImage: "paperplane") {
                    send(WorkSendItem(key: "\(pr.repo)#\(pr.number)", summary: pr.title, line: pr.line))
                }
                .accessibilityIdentifier("github.detail.send")
                if pr.url != nil {
                    Button("Open in browser", systemImage: "safari") { Work.open(pr.url, with: openURL) }
                }
            }
        }
    }

    private func reviewColor(_ s: String) -> Color {
        switch s {
        case "APPROVED": WorkColor.green
        case "CHANGES_REQUESTED": WorkColor.red
        default: WorkColor.grey
        }
    }

    private func checkGlyph(_ s: GhCheckState) -> String {
        switch s {
        case .success: "checkmark.circle.fill"
        case .failure: "xmark.circle.fill"
        case .pending: "clock"
        case .neutral: "minus.circle"
        }
    }

    private func checkColor(_ s: GhCheckState) -> Color {
        switch s {
        case .success: WorkColor.green
        case .failure: WorkColor.red
        case .pending: WorkColor.yellow
        case .neutral: WorkColor.grey
        }
    }
}
