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
    /**
     * The latest status of each folder asked about. Files and Changes share this controller and
     * may follow different folders (Files browses into subfolders or other repos), so a status is
     * always looked up by its folder ([statusOf]), never "the last one loaded".
     */
    var statuses by mutableStateOf<Map<String, WorktreeStatus>>(emptyMap()); private set
    var loading by mutableStateOf(false); private set
    var error by mutableStateOf<String?>(null); private set
    var committing by mutableStateOf(false); private set
    /** The last commit's outcome and the repository it was in, until another commit starts. */
    var outcome by mutableStateOf<CommitOutcome?>(null); private set
    var outcomeRoot by mutableStateOf<String?>(null); private set

    fun statusOf(folder: String?): WorktreeStatus? = folder?.let { statuses[it] }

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
        loading = true
        try {
            val s = hub.openGit().status(folder)
            statuses = (if (folder !in statuses && statuses.size >= 32) emptyMap() else statuses) + (folder to s)
            error = null
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            error = describe(e)
        } finally {
            loading = false
        }
    }

    suspend fun diff(hub: HubController, root: String, path: String): FileDiff = hub.openGit().diff(root, path)

    /**
     * `git add -A && git commit` in [root], the repository of the status the person confirmed
     * (passed in, so a refresh of another folder in between can't redirect the commit), then
     * reload [folder].
     */
    suspend fun commit(hub: HubController, root: String, folder: String, text: String): Boolean {
        if (committing) return false
        committing = true
        outcome = null
        outcomeRoot = root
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
        load(hub, folder)
        return outcome?.ok == true
    }

    companion object {
        private val byHost = mutableMapOf<String, WorktreeController>()
        fun of(host: String): WorktreeController = synchronized(byHost) { byHost.getOrPut(host) { WorktreeController() } }
    }
}
