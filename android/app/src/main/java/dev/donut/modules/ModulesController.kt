package dev.donut.modules

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.donut.Host
import dev.donut.HostStore
import dev.donut.describe
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.donut_ffi.HostFacts
import uniffi.donut_ffi.HostModules
import uniffi.donut_ffi.ModuleShell
import uniffi.donut_ffi.ModuleSpec
import uniffi.donut_ffi.ModuleStatus
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.moduleRegistry

/**
 * One host's modules (#71), the twin of ios/Donut/Modules/ModulesController.swift: the person's
 * choices, the capability probe's facts and what every module can do with them, all decided in
 * the core (`HostModules`, docs/MODULES.md). Choices and facts live in the host's saved record;
 * the facts are probed again in the background once they are 15 minutes old.
 */
class ModulesController(host: Host, private val store: HostStore) {
    val hostId = host.id
    private val book = HostModules(host.modules, host.facts)
    var statuses by mutableStateOf<List<ModuleStatus>>(emptyList()); private set
    var shell by mutableStateOf<ModuleShell>(book.shell()); private set
    var facts by mutableStateOf<HostFacts?>(null); private set
    var probing by mutableStateOf(false); private set
    /** Why the last probe failed (the cached facts, if any, still apply). */
    var probeProblem by mutableStateOf<String?>(null); private set
    /** Bumped on every change of the settings book: a setting's new value changes no status, and
     *  Compose skips an equal [statuses], so composables reading [value] watch this. */
    var revision by mutableStateOf(0L); private set

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var ssh: SshSession? = null
    private var loop: Job? = null

    init { refresh() }

    /** The host's live SSH connection (the hub's), for modules that run host CLIs through the core. */
    val session: SshSession? get() = ssh

    fun status(id: String): ModuleStatus? = statuses.firstOrNull { it.id == id }
    /** On, and the host has what it needs: gate a module's live data on this. */
    fun isAvailable(id: String) = status(id)?.available ?: false
    fun value(id: String, key: String): String {
        @Suppress("UNUSED_VARIABLE") val r = revision
        return book.value(id, key) ?: ""
    }

    fun setEnabled(id: String, on: Boolean) { book.setEnabled(id, on); save() }

    fun setValue(id: String, key: String, value: String): Boolean {
        if (!book.setValue(id, key, value)) return false
        save(); return true
    }

    /** Move a module to [to] in the order (a drag, or Move up / Move down). */
    fun move(id: String, to: Int) { book.moveModule(id, to.coerceAtLeast(0).toUInt()); save() }

    /** A new SSH connection to the host (the hub's): probe now if due, and keep checking while it lives. */
    fun connected(s: SshSession) {
        ssh = s
        loop?.cancel()
        loop = scope.launch {
            while (isActive) {
                if (book.probeDue(nowMs())) probe()
                delay(300_000)
            }
        }
    }

    /** "Check again" in the Modules screen. */
    fun reprobe() { scope.launch { probe() } }

    fun stop() { loop?.cancel(); loop = null; ssh = null; scope.cancel() }

    private suspend fun probe() {
        val s = ssh ?: return
        if (probing || s.isClosed()) return
        probing = true
        try {
            book.setFacts(s.probeHost())
            probeProblem = null
            store.setFacts(hostId, book.factsJson())
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            probeProblem = describe(e)
        } finally {
            probing = false
            refresh()
        }
    }

    private fun save() { store.setModules(hostId, book.settingsJson()); refresh() }

    private fun refresh() {
        revision++
        statuses = book.statuses()
        shell = book.shell()
        facts = book.facts()
    }

    companion object {
        /** Every module the app knows, in the default order. */
        val registry: List<ModuleSpec> by lazy { moduleRegistry() }
        fun spec(id: String): ModuleSpec? = registry.firstOrNull { it.id == id }
        private fun nowMs() = System.currentTimeMillis().toULong()
    }
}
