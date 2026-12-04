package dev.donut

import android.view.KeyEvent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.SavedStateHandle
import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty

/**
 * The window's navigation and the terminal on screen: the Android twin of
 * ios/Donut/Window/WindowModel.swift. It lives in DonutModel (a ViewModel), so a fold, an unfold or
 * a window resize keeps the open host, the screen and the session on screen even when the activity
 * is recreated; the navigation also rides the saved state, as the rememberSaveables it replaces did.
 * The keyboard shortcuts and the command palette act through it.
 */
class WindowModel(private val saved: SavedStateHandle, val sessions: SessionStore) {
    /** The saved hosts, attached by each new activity. */
    var hosts: HostStore? = null
    /** The app lock is up: no shortcut or palette action opens anything behind it. */
    var isLocked: () -> Boolean = { false }

    /** The launch-time focus pin has been applied (once per window, not per recreate). */
    var started by saved("started", false)
    /** The open host, if any. */
    var openId by saved<String?>("openId", null)
    /** null = no terminal; "" = shell; else the command it opened with (e.g. hc attach t3). */
    var terminal by saved<String?>("terminal", null)
    var browsing by saved("browsing", false)
    /** Every saved host at once (#6); an agent opened from it returns to it. */
    var fleet by saved("fleet", false)
    /** The session on screen while [terminal] is set. Not saved: the sessions die with the process. */
    var sessionId by mutableStateOf<String?>(null)
    var paletteOpen by mutableStateOf(false)
    /**
     * The open host's agent whose full-screen chat shows (#32): from an agent row, a push's tap
     * (#31) or a chat link (#30). A terminal opened from it comes back to it.
     */
    var chat by saved<String?>("chat", null)
    /**
     * Counts the chats opened from outside (a tap or a link), so one for the chat that is already
     * open still starts it afresh, its Changes or Voice closed.
     */
    var chatTap by saved("chatTap", 0)
    /** A screen under the host that a link asked for (Company, Forwards, Focus); HostScreen opens it and clears it. */
    var hostEntry by mutableStateOf<DeepLink.Dest?>(null)

    private fun <T> saved(key: String, initial: T) = object : ReadWriteProperty<Any?, T> {
        @Suppress("UNCHECKED_CAST")
        private val state = mutableStateOf(if (saved.contains(key)) saved.get<T>(key) as T else initial)
        override fun getValue(thisRef: Any?, property: KProperty<*>): T = state.value
        override fun setValue(thisRef: Any?, property: KProperty<*>, value: T) { state.value = value; saved[key] = value }
    }

    private fun host(id: String?) = id?.let { i -> hosts?.hosts?.firstOrNull { it.id == i } }

    // ---- navigation

    fun openHost(id: String) {
        if (isLocked()) return
        openId = id; terminal = null; sessionId = null; browsing = false; fleet = false; chat = null; hostEntry = null
    }

    fun closeHost() { openId = null; terminal = null; sessionId = null; browsing = false; chat = null; hostEntry = null }

    /** An agent's chat over its host, from outside (a push's tap, ChatRoute, a chat link). */
    fun openChat(hostId: String, address: String) {
        if (isLocked()) return
        openHost(hostId); chat = address; chatTap += 1
    }

    /**
     * What a `donut://` link asks for, that screen alone. Only once unlocked, and only for a host
     * that is still saved and pinned (it may have been edited while the link waited).
     */
    fun openLink(l: DeepLink) {
        if (isLocked()) return
        val h = hosts?.hosts?.firstOrNull { it.id == l.hostId && it.pin != null } ?: return
        when (val to = l.to) {
            is DeepLink.Dest.Chat -> openChat(h.id, to.address)
            DeepLink.Dest.Files -> openFiles(h.id)
            DeepLink.Dest.Shell -> { openHost(h.id); openTerminal(h, null) }
            is DeepLink.Dest.Agent -> { openHost(h.id); openTerminal(h, uniffi.donut_ffi.attachCommand(to.address)) }
            else -> {
                openHost(h.id)
                hostEntry = to.takeIf { it is DeepLink.Dest.Company || it is DeepLink.Dest.Forwards || it is DeepLink.Dest.Focus }
            }
        }
    }

    fun openFiles(id: String) {
        if (isLocked()) return
        openHost(id); browsing = true
    }

    fun openFleet() {
        if (isLocked()) return
        closeHost(); fleet = true
    }

    /** Open (or bring back) the session for [command] on [host] (null: the login shell). */
    fun openTerminal(host: Host, command: String?) {
        if (isLocked()) return
        val cmd = command?.ifEmpty { null }
        if (openId != host.id) openId = host.id
        browsing = false
        sessionId = sessions.open(host.copy(startCommand = cmd), cmd) { pin -> hosts?.setPin(host.id, pin) }.id
        terminal = cmd ?: ""
    }

    /** Leave the terminal (its session keeps running); from the fleet, back to the fleet. */
    fun closeTerminal() {
        terminal = null; sessionId = null
        if (fleet) openId = null
    }

    /**
     * The terminal is up with no session on screen: after the process was killed and restored,
     * open it again; a session that was closed under it (the oldest past the limit) leaves it.
     */
    fun restoreOrClose(current: Host?) {
        val t = terminal ?: return
        if (sessionId == null && current != null) openTerminal(current, t) else closeTerminal()
    }

    /**
     * The session on screen, if a terminal is. None while the files cover it (two panes: Files
     * opened from the host beside a terminal), so Ctrl+Shift+W or Ctrl+Tab never act on a session
     * the user cannot see.
     */
    val onScreen: SessionStore.Session? get() =
        if (terminal == null || browsing) null else sessions.sessions.firstOrNull { it.id == sessionId }

    /** The host this window is "on": the terminal's, else the open one, else the only one. */
    val currentHostId: String? get() = onScreen?.host?.id ?: openId ?: hosts?.hosts?.singleOrNull()?.id

    /**
     * Bring a session up: in place when a terminal is up, else navigate to it. Either way it ends on
     * screen: files covering the terminal give way, and the open host follows the session's.
     */
    fun show(s: SessionStore.Session) {
        if (isLocked()) return
        if (openId != s.host.id) openId = s.host.id
        browsing = false
        if (terminal == null) terminal = s.command ?: ""
        sessionId = s.id
    }

    // ---- commands (hardware keyboard, palette)

    /** New shell: a fresh session on the current host (not the existing shell); no host, the palette. */
    fun newShell(hostId: String? = null) {
        if (isLocked()) return
        val h = host(hostId ?: currentHostId) ?: run { paletteOpen = true; return }
        show(sessions.open(h, null, fresh = true) { pin -> hosts?.setPin(h.id, pin) })
    }

    /** The n-th open session (1-based). */
    fun selectSession(n: Int) {
        if (isLocked() || n < 1 || n > sessions.sessions.size) return
        show(sessions.sessions[n - 1])
    }

    /** The next or previous session, wrapping. */
    fun cycleSession(delta: Int) {
        val all = sessions.sessions.toList()
        if (isLocked() || all.isEmpty()) return
        val at = onScreen?.let { s -> all.indexOfFirst { it.id == s.id } }?.takeIf { it >= 0 }
        show(all[at?.let { ((it + delta) % all.size + all.size) % all.size } ?: 0])
    }

    /** Close the session on screen; the next one takes its place, or the terminal goes. */
    fun closeSession() {
        if (isLocked()) return
        val id = onScreen?.id ?: return
        val next = sessions.sessions.firstOrNull { it.id != id }
        sessions.close(id)
        if (next == null) closeTerminal() else sessionId = next.id
    }

    fun openPalette() { if (!isLocked()) paletteOpen = true }

    fun run(c: Shortcut) = when (c) {
        Shortcut.NewShell -> newShell()
        Shortcut.CloseSession -> closeSession()
        Shortcut.NextSession -> cycleSession(1)
        Shortcut.PreviousSession -> cycleSession(-1)
        Shortcut.Palette -> openPalette()
        is Shortcut.Session -> selectSession(c.n)
    }
}

/**
 * Two panes (hosts or agents beside the host, terminal or files) at medium width and up, as the
 * iPad's regular size class: an unfolded foldable, a tablet, a large window. A phone in landscape
 * is wide but short (compact height) and keeps the phone layout, where the keyboard needs the room.
 */
fun isWide(widthDp: Int, heightDp: Int) = widthDp >= 600 && heightDp >= 480

/** A hardware-keyboard command (ios/Donut/Window/DonutCommands.swift). */
sealed interface Shortcut {
    data object NewShell : Shortcut
    data object CloseSession : Shortcut
    data object NextSession : Shortcut
    data object PreviousSession : Shortcut
    data object Palette : Shortcut
    data class Session(val n: Int) : Shortcut

    companion object {
        /**
         * The terminal owns Ctrl+letter (Ctrl+W deletes a word, Ctrl+K kills a line, Ctrl+T
         * transposes), so the app's commands are Meta (⌘ / the Search or Windows key) or Ctrl+Shift,
         * as desktop terminals do: Meta or Ctrl+Shift with T (new shell), W (close), K (palette),
         * 1-9 (that session), Shift+] / Shift+[ (next / previous), and Ctrl+Tab / Ctrl+Shift+Tab.
         * Alt is never one of them (Alt+key is Esc-prefixed in a terminal).
         */
        fun match(keyCode: Int, meta: Boolean, ctrl: Boolean, shift: Boolean, alt: Boolean): Shortcut? {
            if (alt) return null
            if (keyCode == KeyEvent.KEYCODE_TAB && ctrl && !meta) return if (shift) PreviousSession else NextSession
            val primary = (meta && !ctrl) || (ctrl && shift && !meta)
            if (!primary) return null
            return when (keyCode) {
                KeyEvent.KEYCODE_T -> NewShell
                KeyEvent.KEYCODE_W -> CloseSession
                KeyEvent.KEYCODE_K -> Palette
                KeyEvent.KEYCODE_RIGHT_BRACKET -> if (shift) NextSession else null
                KeyEvent.KEYCODE_LEFT_BRACKET -> if (shift) PreviousSession else null
                in KeyEvent.KEYCODE_1..KeyEvent.KEYCODE_9 -> Session(keyCode - KeyEvent.KEYCODE_0)
                else -> null
            }
        }

        fun of(e: KeyEvent) = match(e.keyCode, e.isMetaPressed, e.isCtrlPressed, e.isShiftPressed, e.isAltPressed)

        /** What Meta+/ lists (Android's keyboard shortcuts helper, the ⌘ overlay's twin). */
        val listed = listOf(
            Triple("New shell", KeyEvent.KEYCODE_T, KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON),
            Triple("Close session", KeyEvent.KEYCODE_W, KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON),
            Triple("Next session", KeyEvent.KEYCODE_TAB, KeyEvent.META_CTRL_ON),
            Triple("Previous session", KeyEvent.KEYCODE_TAB, KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON),
            Triple("Session 1-9", KeyEvent.KEYCODE_1, KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON),
            Triple("Command palette", KeyEvent.KEYCODE_K, KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON),
        )
    }
}
