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

    private(set) var status: WorktreeStatus?
    private(set) var loading = false
    private(set) var error: String?
    private(set) var committing = false
    /// The last commit's outcome, until the folder changes or another commit starts.
    private(set) var outcome: CommitOutcome?

    /// The status of `folder`'s repository. A newer folder wins over a slower older answer.
    func load(_ files: FilesController, folder: String) async {
        if status?.folder != folder { outcome = nil }
        guard let git = files.git() else { error = "Not connected."; return }
        loading = true
        defer { loading = false }
        do {
            let s = try await git.status(folder: folder)
            guard !Task.isCancelled else { return }
            status = s
            error = nil
        } catch {
            if !Task.isCancelled { self.error = TerminalController.describe(error) }
        }
    }

    func diff(_ files: FilesController, root: String, path: String) async throws -> FileDiff {
        guard let git = files.git() else { throw DonutError.Network(detail: "Not connected.") }
        return try await git.diff(root: root, path: path)
    }

    /// `git add -A && git commit` in the status's repository (the view asked first).
    func commit(_ files: FilesController, message: String) async -> Bool {
        guard let root = status?.root, let folder = status?.folder, let git = files.git(), !committing else { return false }
        committing = true
        outcome = nil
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
