package dev.donut.modules.changes

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.donut.HubController
import dev.donut.describe
import uniffi.donut_ffi.CommitOutcome
import uniffi.donut_ffi.FileDiff
import uniffi.donut_ffi.RemoteFiles
import uniffi.donut_ffi.WorktreeStatus

/**
 * One host's git working tree and files for the Files and Changes modules (#75): the status of
 * the folder shown, one file's diff, a commit, and an SFTP session for the listing. Runs in the
 * core (`HostGit`) over the hub's connection; the core sends the folder, paths and message on
 * stdin, never in a command. The twin of iOS `WorktreeController`.
 */
class WorktreeController private constructor() {
    var status by mutableStateOf<WorktreeStatus?>(null); private set
    var loading by mutableStateOf(false); private set
    var error by mutableStateOf<String?>(null); private set
    var committing by mutableStateOf(false); private set
    /** The last commit's outcome, until the folder changes or another commit starts. */
    var outcome by mutableStateOf<CommitOutcome?>(null); private set

    private var files: RemoteFiles? = null

    /** The SFTP session for listings (reopened when the connection under it was replaced). */
    suspend fun files(hub: HubController): RemoteFiles = files ?: hub.openFiles().also { files = it }

    /** List `dir`, reopening SFTP once if the old session died with its connection. */
    suspend fun list(hub: HubController, dir: String) = try {
        files(hub).list(dir)
    } catch (e: Exception) {
        if (e is kotlinx.coroutines.CancellationException) throw e
        files = null
        files(hub).list(dir)
    }

    suspend fun load(hub: HubController, folder: String) {
        if (status?.folder != folder) outcome = null
        loading = true
        try {
            status = hub.openGit().status(folder)
            error = null
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            error = describe(e)
        } finally {
            loading = false
        }
    }

    suspend fun diff(hub: HubController, root: String, path: String): FileDiff = hub.openGit().diff(root, path)

    /** `git add -A && git commit` in the status's repository (the view asked first). */
    suspend fun commit(hub: HubController, text: String): Boolean {
        val s = status ?: return false
        val root = s.root ?: return false
        if (committing) return false
        committing = true
        outcome = null
        try {
            outcome = try {
                hub.openGit().commit(root, text)
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                CommitOutcome(false, null, describe(e))
            }
        } finally {
            committing = false
        }
        load(hub, s.folder)
        return outcome?.ok == true
    }

    companion object {
        private val byHost = mutableMapOf<String, WorktreeController>()
        fun of(host: String): WorktreeController = synchronized(byHost) { byHost.getOrPut(host) { WorktreeController() } }
    }
}
