import Foundation
import Observation

/// One host's GitHub list (#76): the view (Mine / Watched), the kind (PRs / Issues), the search,
/// and what the host's `gh` last answered. Kept per host for the app's life, so switching tabs
/// doesn't refetch; a refresh that fails keeps the list showing (with a warning), as the mod does.
@MainActor @Observable
final class GithubModel {
    private static var byHost: [UUID: GithubModel] = [:]
    static func of(_ host: UUID) -> GithubModel {
        if let m = byHost[host] { return m }
        let m = GithubModel()
        byHost[host] = m
        return m
    }

    var view: GhView = .mine
    var kind: GhKind = .pr
    /// The search that was submitted (the field's text until then is the view's own).
    var query = ""
    private(set) var prs: [GhPr] = []
    private(set) var issues: [GhIssue] = []
    private(set) var total: UInt32 = 0
    private(set) var problem: WorkProblem?
    /// A refresh failed but the last list is still shown.
    private(set) var warning: String?
    private(set) var loading = false
    private(set) var loadedAt: Date?
    private var seq = 0

    /// Fetch the list for the current view, kind and search. Only the newest request may fill it.
    func load(_ ssh: SshSession?, watched: [String]) async {
        guard let ssh else { return }
        seq += 1
        let mine = seq
        loading = true
        defer { if mine == seq { loading = false } }
        let request = GhSearchRequest(view: view, kind: kind, query: query, watched: watched)
        do {
            let r = try await ssh.githubSearch(request: request)
            guard mine == seq else { return }
            loadedAt = Date()
            if let p = r.problem {
                let shown = kind == .pr ? !prs.isEmpty : !issues.isEmpty
                if case .failed(let d) = p, shown { warning = d; return }
                problem = p
                prs = []; issues = []; total = 0
                return
            }
            problem = nil; warning = nil
            prs = r.prs; issues = r.issues; total = r.total
        } catch {
            guard mine == seq else { return }
            let why = TerminalController.describe(error)
            if prs.isEmpty && issues.isEmpty { problem = .failed(detail: why) } else { warning = why }
        }
    }

    /// Stale after three minutes (the mod's poll).
    var due: Bool { loadedAt.map { Date().timeIntervalSince($0) >= 180 } ?? true }
}
