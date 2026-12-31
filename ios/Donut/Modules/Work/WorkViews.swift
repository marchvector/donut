import SwiftUI

/// What the Work modules (GitHub #76, Jira #77) share: Send to agent, the problem a host CLI
/// reported (with how to fix it), the "greyed" view when the host lacks the tool, and the age of a
/// row. The data itself comes from the core (`SshSession.githubSearch`, `jiraIssues`), cleaned.

/// A PR, issue or ticket on its way to an agent: `line` is what the agent gets first (repo or key,
/// number, author, title, state, link, built in the core), then the person's prompt.
struct WorkSendItem: Identifiable, Equatable {
    var id: String { key }
    let key: String
    let summary: String
    let line: String
}

enum Work {
    static var nowMs: UInt64 { UInt64(Date().timeIntervalSince1970 * 1000) }
    static func age(_ ms: UInt64?) -> String { ms.map { workAge(thenMs: $0, nowMs: nowMs) } ?? "" }

    /// Open a link from a host CLI: the core only lets https through; check again here.
    static func open(_ url: String?, with openURL: OpenURLAction) {
        guard let url, url.hasPrefix("https://"), let u = URL(string: url) else { return }
        openURL(u)
    }
}

/// When the module is off or the host lacks the tool: its name, the hint and Set up.
struct WorkUnavailable: View {
    let ctx: ModuleContext
    let detail: String

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label(ctx.status.title, systemImage: ModuleIcon.of(ctx.id)).font(.headline).foregroundStyle(Theme.dim)
            Text(detail).font(.subheadline).foregroundStyle(Theme.dim)
            ModuleAvailability(ctx: ctx)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("work.unavailable.\(ctx.id)")
    }
}

/// What a host CLI said is wrong, and how to put it right on the host. Nothing here runs a
/// command on the host: the steps are for a terminal (More → Shell).
struct WorkProblemView: View {
    let problem: WorkProblem
    /// "gh" or "twg".
    let tool: String
    let retry: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label(title, systemImage: icon).font(.headline)
            Text(detail).font(.subheadline).foregroundStyle(Theme.dim)
            if let command {
                Text(command).font(Theme.monoSmall).textSelection(.enabled)
                    .padding(8).background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
            }
            Button("Try again", systemImage: "arrow.clockwise", action: retry)
                .accessibilityIdentifier("work.retry")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("work.problem")
    }

    private var title: String {
        switch problem {
        case .missing: "\(tool) isn't installed on this host"
        case .loggedOut: "\(tool) isn't signed in"
        case .keychainLocked: "The keychain is locked"
        case .upgrade: "\(tool) needs an update"
        case .noRepos: "No watched repos yet"
        case .failed: "Couldn't load"
        }
    }

    private var icon: String {
        switch problem {
        case .keychainLocked: "lock"
        case .noRepos: "eye"
        case .failed: "exclamationmark.triangle"
        default: "wrench.and.screwdriver"
        }
    }

    private var detail: String {
        switch problem {
        case .missing: tool == "gh" ? "Install the GitHub CLI on the host." : "Install Atlassian's twg CLI on the host so it's on the login shell's PATH (or in ~/.local/bin)."
        case .loggedOut: "Sign in on the host, in a terminal. donut never sees or stores the token."
        case .keychainLocked: "\(tool)'s login is in the host's login keychain, which is locked for SSH sessions until it's unlocked."
        case .upgrade: "\(tool) is below the version it needs."
        case .noRepos: "Choose the repos Watched lists in Settings → Modules → GitHub."
        case .failed(let d): d
        }
    }

    private var command: String? {
        switch problem {
        case .missing: tool == "gh" ? "brew install gh" : "twg setup"
        case .loggedOut: tool == "gh" ? "gh auth login" : "twg login"
        case .keychainLocked: "security unlock-keychain"
        case .upgrade: "\(tool) upgrade"
        case .noRepos, .failed: nil
        }
    }
}

/// Send to agent: pick a running agent, add a prompt, and the item's line plus the prompt are
/// typed into its terminal (hc `terminal.send`, Enter pressed). The last agent used is
/// remembered per host.
struct SendToAgentSheet: View {
    let item: WorkSendItem
    let hostId: UUID
    let hub: HubController
    @Environment(\.dismiss) private var dismiss
    @State private var agent: String = ""
    @State private var prompt = ""
    @State private var sending = false
    @State private var failure: String?

    private var key: String { "work.send.agent.\(hostId.uuidString)" }

    var body: some View {
        NavigationStack {
            Form {
                Section("Sending") {
                    Text(item.key).font(.headline)
                    Text(item.summary).font(.subheadline).foregroundStyle(Theme.dim)
                }
                Section("Agent") {
                    if hub.agents.isEmpty {
                        Text("No agents running on this host.").foregroundStyle(Theme.dim)
                    } else {
                        Picker("Agent", selection: $agent) {
                            ForEach(hub.agents, id: \.address) { a in
                                Text("\(a.name) · \(a.state)").tag(a.address)
                            }
                        }
                        .pickerStyle(.inline)
                        .labelsHidden()
                        .accessibilityIdentifier("work.send.agent")
                    }
                }
                Section {
                    TextField("What should the agent do with it? (optional)", text: $prompt, axis: .vertical)
                        .lineLimit(3...8)
                        .accessibilityIdentifier("work.send.prompt")
                } header: { Text("Prompt") } footer: {
                    Text("The agent gets the item's key, title, state and link, then your prompt.")
                }
                if let failure {
                    Text(failure).foregroundStyle(Theme.danger).accessibilityIdentifier("work.send.error")
                }
            }
            .navigationTitle("Send to agent")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(sending ? "Sending…" : "Send") { Task { await send() } }
                        .disabled(sending || agent.isEmpty)
                        .accessibilityIdentifier("work.send.go")
                }
            }
            .onAppear(perform: pickDefault)
        }
    }

    private func pickDefault() {
        guard agent.isEmpty else { return }
        let last = UserDefaults.standard.string(forKey: key)
        agent = (hub.agents.first { $0.address == last } ?? hub.agents.first { $0.state == "idle" } ?? hub.agents.first)?.address ?? ""
    }

    private func send() async {
        guard let core = hub.hub, hub.agents.contains(where: { $0.address == agent }) else {
            failure = "That agent isn't running. Pick another."
            return
        }
        let extra = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        sending = true
        defer { sending = false }
        do {
            _ = try await core.sendReply(address: agent, text: item.line + (extra.isEmpty ? "" : "\n\n" + extra), force: false)
            UserDefaults.standard.set(agent, forKey: key)
            dismiss()
        } catch {
            failure = "Send failed: \(TerminalController.describe(error))"
        }
    }
}

/// A coloured state pill.
struct WorkChip: View {
    let text: String
    let color: Color

    var body: some View {
        Text(text).font(.caption2.weight(.semibold)).padding(.horizontal, 5).padding(.vertical, 1)
            .foregroundStyle(color).background(color.opacity(0.15), in: RoundedRectangle(cornerRadius: 4))
    }
}

enum WorkColor {
    static let green = Color(red: 0.29, green: 0.81, blue: 0.59)
    static let red = Color(red: 0.97, green: 0.44, blue: 0.41)
    static let purple = Color(red: 0.62, green: 0.56, blue: 0.94)
    static let grey = Color(red: 0.54, green: 0.58, blue: 0.64)
    static let yellow = Color(red: 0.96, green: 0.80, blue: 0.28)
    static let blue = Color(red: 0.34, green: 0.62, blue: 1.0)
    static let orange = Color(red: 1.0, green: 0.55, blue: 0.0)
}
