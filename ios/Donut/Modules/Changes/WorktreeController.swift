import Foundation
import Observation

/// One host's git working tree for the Files and Changes modules (#75): the status of the folder
/// shown, one file's diff, and a commit. Runs in the core (`HostGit`) over the Files connection;
/// the core sends the folder, paths and message on stdin, never in a command.
@MainActor @Observable
final class WorktreeController {
    private static var byHost: [UUID: WorktreeController] = [:]
    static func of(_ host: UUID) -> WorktreeController {
        if let w = byHost[host] { return w }
        let w = WorktreeController()
        byHost[host] = w
        return w
    }

    /// The latest status of each folder asked about. Files and Changes share this controller and
    /// may follow different folders (Files browses into subfolders or other repos), so a status is
    /// always looked up by its folder, never "the last one loaded".
    private(set) var statuses: [String: WorktreeStatus] = [:]
    private(set) var loading = false
    private(set) var error: String?
    private(set) var committing = false
    /// The last commit's outcome and the repository it was in, until another commit starts.
    private(set) var outcome: CommitOutcome?
    private(set) var outcomeRoot: String?

    /// `folder`'s status, if one has arrived.
    func status(of folder: String?) -> WorktreeStatus? { folder.flatMap { statuses[$0] } }

    /// The status of `folder`'s repository. A cancelled (superseded) load keeps nothing.
    func load(_ files: FilesController, folder: String) async {
        guard let git = files.git() else { error = "Not connected."; return }
        loading = true
        defer { loading = false }
        do {
            let s = try await git.status(folder: folder)
            guard !Task.isCancelled else { return }
            if statuses[folder] == nil && statuses.count >= 32 { statuses.removeAll() }
            statuses[folder] = s
            error = nil
        } catch {
            if !Task.isCancelled { self.error = TerminalController.describe(error) }
        }
    }

    func diff(_ files: FilesController, root: String, path: String) async throws -> FileDiff {
        guard let git = files.git() else { throw DonutError.Network(detail: "Not connected.") }
        return try await git.diff(root: root, path: path)
    }

    /// `git add -A && git commit` in `root`, the repository of the status the person confirmed
    /// (passed in, so a refresh of another folder in between can't redirect the commit), then
    /// reload `folder`.
    func commit(_ files: FilesController, root: String, folder: String, message: String) async -> Bool {
        guard let git = files.git(), !committing else { return false }
        committing = true
        outcome = nil
        outcomeRoot = root
        defer { committing = false }
        do {
            outcome = try await git.commit(root: root, message: message)
        } catch {
            outcome = CommitOutcome(ok: false, hash: nil, output: TerminalController.describe(error))
        }
        await load(files, folder: folder)
        return outcome?.ok == true
    }
}
