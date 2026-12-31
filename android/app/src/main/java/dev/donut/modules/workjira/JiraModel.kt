package dev.donut.modules.workjira

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.donut.describe
import uniffi.donut_ffi.JiraGroup
import uniffi.donut_ffi.JiraRequest
import uniffi.donut_ffi.JiraView
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.WorkProblem

/**
 * One host's Jira list (#77), the twin of ios/.../WorkJira/JiraModel.swift: the view (Mine /
 * Sprint / All), the search, and what the host's `twg` last answered, grouped by status in the
 * core. A refresh that fails keeps the list showing unless twg itself needs setting up.
 */
class JiraModel(scope: String) {
    var view by mutableStateOf(when (scope) { "sprint" -> JiraView.SPRINT; "all" -> JiraView.ALL; else -> JiraView.MINE })
    var query by mutableStateOf("")
    var groups by mutableStateOf<List<JiraGroup>>(emptyList()); private set
    var count by mutableStateOf(0u); private set
    var more by mutableStateOf(false); private set
    var problem by mutableStateOf<WorkProblem?>(null); private set
    var warning by mutableStateOf<String?>(null); private set
    var loading by mutableStateOf(false); private set
    var loadedAt by mutableStateOf<Long?>(null); private set
    private var seq = 0
    /** The request the shown list answers: a failed refresh keeps the list only for the same one. */
    private var shownFor: String? = null

    suspend fun load(ssh: SshSession?, projects: List<String>) {
        if (ssh == null) return
        val mine = ++seq
        loading = true
        val asked = "$view|$query|$projects"
        try {
            val r = ssh.jiraIssues(JiraRequest(view, projects, query))
            if (mine != seq) return
            loadedAt = System.currentTimeMillis()
            val p = r.problem
            if (p != null) {
                if (p is WorkProblem.Failed && shownFor == asked && groups.isNotEmpty()) { warning = p.detail; return }
                problem = p; warning = null; shownFor = null; groups = emptyList(); count = 0u; more = false
                return
            }
            problem = null; warning = null; shownFor = asked
            groups = r.groups; count = r.count; more = r.more
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            if (mine != seq) return
            if (shownFor == asked && groups.isNotEmpty()) {
                warning = describe(e)
            } else {
                problem = WorkProblem.Failed(describe(e)); warning = null; shownFor = null
                groups = emptyList(); count = 0u; more = false
            }
        } finally {
            if (mine == seq) loading = false
        }
    }

    val due: Boolean get() = loadedAt?.let { System.currentTimeMillis() - it >= 180_000 } ?: true

    companion object {
        private val byHost = mutableMapOf<String, JiraModel>()
        fun of(host: String, scope: String): JiraModel = byHost.getOrPut(host) { JiraModel(scope) }
    }
}
