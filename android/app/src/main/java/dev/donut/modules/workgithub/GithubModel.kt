package dev.donut.modules.workgithub

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.donut.describe
import uniffi.donut_ffi.GhIssue
import uniffi.donut_ffi.GhKind
import uniffi.donut_ffi.GhPr
import uniffi.donut_ffi.GhSearchRequest
import uniffi.donut_ffi.GhView
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.WorkProblem

/**
 * One host's GitHub list (#76), the twin of ios/.../WorkGithub/GithubModel.swift: the view
 * (Mine / Watched), the kind (PRs / Issues), the search, and what the host's `gh` last answered.
 * Kept per host for the app's life; a refresh that fails keeps the list showing, with a warning.
 */
class GithubModel {
    var view by mutableStateOf(GhView.MINE)
    var kind by mutableStateOf(GhKind.PR)
    /** The submitted search. */
    var query by mutableStateOf("")
    var prs by mutableStateOf<List<GhPr>>(emptyList()); private set
    var issues by mutableStateOf<List<GhIssue>>(emptyList()); private set
    var total by mutableStateOf(0u); private set
    var problem by mutableStateOf<WorkProblem?>(null); private set
    var warning by mutableStateOf<String?>(null); private set
    var loading by mutableStateOf(false); private set
    var loadedAt by mutableStateOf<Long?>(null); private set
    private var seq = 0
    /** The request the shown list answers: a failed refresh keeps the list only for the same one. */
    private var shownFor: String? = null

    /** Fetch the list for the current view, kind and search. Only the newest request may fill it. */
    suspend fun load(ssh: SshSession?, watched: List<String>) {
        if (ssh == null) return
        val mine = ++seq
        loading = true
        val asked = "$view|$kind|$query|$watched"
        try {
            val r = ssh.githubSearch(GhSearchRequest(view, kind, query, watched))
            if (mine != seq) return
            loadedAt = System.currentTimeMillis()
            val p = r.problem
            if (p != null) {
                val shown = shownFor == asked && (if (kind == GhKind.PR) prs.isNotEmpty() else issues.isNotEmpty())
                if (p is WorkProblem.Failed && shown) { warning = p.detail; return }
                problem = p; warning = null; shownFor = null; prs = emptyList(); issues = emptyList(); total = 0u
                return
            }
            problem = null; warning = null; shownFor = asked
            prs = r.prs; issues = r.issues; total = r.total
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            if (mine != seq) return
            if (shownFor == asked && (prs.isNotEmpty() || issues.isNotEmpty())) {
                warning = describe(e)
            } else {
                problem = WorkProblem.Failed(describe(e)); warning = null; shownFor = null
                prs = emptyList(); issues = emptyList(); total = 0u
            }
        } finally {
            if (mine == seq) loading = false
        }
    }

    /** Stale after three minutes (the mod's poll). */
    val due: Boolean get() = loadedAt?.let { System.currentTimeMillis() - it >= 180_000 } ?: true

    companion object {
        private val byHost = mutableMapOf<String, GithubModel>()
        fun of(host: String): GithubModel = byHost.getOrPut(host) { GithubModel() }
    }
}
