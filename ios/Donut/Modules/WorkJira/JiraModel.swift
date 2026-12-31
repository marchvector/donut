import Foundation
import Observation

/// One host's Jira list (#77): the view (Mine / Sprint / All), the search, and what the host's
/// `twg` last answered, grouped by status in the core. Kept per host for the app's life; a refresh
/// that fails keeps the list showing (with a warning) unless twg itself needs setting up.
@MainActor @Observable
final class JiraModel {
    private static var byHost: [UUID: JiraModel] = [:]
    static func of(_ host: UUID, scope: String) -> JiraModel {
        if let m = byHost[host] { return m }
        let m = JiraModel()
        m.view = scope == "sprint" ? .sprint : scope == "all" ? .all : .mine
        byHost[host] = m
        return m
    }

    var view: JiraView = .mine
    /// The submitted search: a key, text or JQL.
    var query = ""
    private(set) var groups: [JiraGroup] = []
    private(set) var count: UInt32 = 0
    private(set) var more = false
    private(set) var problem: WorkProblem?
    private(set) var warning: String?
    private(set) var loading = false
    private(set) var loadedAt: Date?
    private var seq = 0
    /// The request the shown list answers: a failed refresh keeps the list only for the same one.
    private var shownFor: String?

    func load(_ ssh: SshSession?, projects: [String]) async {
        guard let ssh else { return }
        seq += 1
        let mine = seq
        loading = true
        defer { if mine == seq { loading = false } }
        let asked = "\(view)|\(query)|\(projects)"
        do {
            let r = try await ssh.jiraIssues(request: JiraRequest(view: view, projects: projects, query: query))
            guard mine == seq else { return }
            loadedAt = Date()
            if let p = r.problem {
                if case .failed(let d) = p, shownFor == asked, !groups.isEmpty { warning = d; return }
                problem = p; warning = nil; shownFor = nil
                groups = []; count = 0; more = false
                return
            }
            problem = nil; warning = nil; shownFor = asked
            groups = r.groups; count = r.count; more = r.more
        } catch {
            guard mine == seq else { return }
            let why = TerminalController.describe(error)
            if shownFor == asked && !groups.isEmpty {
                warning = why
            } else {
                problem = .failed(detail: why); warning = nil; shownFor = nil
                groups = []; count = 0; more = false
            }
        }
    }

    var due: Bool { loadedAt.map { Date().timeIntervalSince($0) >= 180 } ?? true }
}
