package dev.donut

import androidx.compose.runtime.mutableStateListOf
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/** Every open terminal across hosts; sessions outlive the screen that opened them. */
class SessionStore {
    class Session(val id: String, val host: Host, val command: String?, val controller: TerminalController) {
        val label: String get() = controller.title.ifEmpty {
            command?.takeIf { "hc attach" in it }?.substringAfterLast(' ')?.trim('\'') ?: host.name
        }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    val sessions = mutableStateListOf<Session>()

    /** Numbers `fresh` sessions so a second shell on the same host gets its own key. */
    private var serial = 0

    /**
     * The open session for this host + command, or a new one (connecting in the background).
     * `fresh` always opens a new one (the new-shell shortcut). Opening past the limit closes the oldest.
     */
    fun open(host: Host, command: String?, fresh: Boolean = false, onPin: (String) -> Unit): Session {
        var key = "${host.id}|${command ?: ""}"
        if (fresh) key += "#${++serial}"
        else sessions.firstOrNull { it.id == key }?.let { s ->
            if (s.controller.phase is Phase.Ended || s.controller.phase is Phase.Failed) scope.launch { s.controller.connect() }
            return s
        }
        val s = Session(key, host, command, TerminalController(host.copy(startCommand = command), onPin))
        sessions += s
        if (sessions.size > LIMIT) close(sessions.first().id)
        scope.launch { s.controller.connect() }
        return s
    }

    fun close(id: String) {
        val s = sessions.firstOrNull { it.id == id } ?: return
        sessions.remove(s)
        scope.launch { s.controller.disconnect() }
    }

    fun closeAll() = sessions.toList().forEach { close(it.id) }

    fun networkChanged() = sessions.forEach { it.controller.networkChanged() }

    companion object { const val LIMIT = 8 }
}
