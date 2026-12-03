package dev.donut

import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.concurrent.atomic.AtomicBoolean
import uniffi.donut_ffi.DonutException
import uniffi.donut_ffi.KeyMods
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.TermKey
import uniffi.donut_ffi.TerminalObserver
import uniffi.donut_ffi.TerminalSession

sealed interface Phase {
    data object Connecting : Phase
    data class ConfirmPin(val fingerprint: String) : Phase
    data class PinMismatch(val expected: String, val got: String) : Phase
    data object Live : Phase
    data class Ended(val why: String) : Phase
    data class Failed(val why: String) : Phase
}

enum class Sticky { OFF, ONCE, LOCKED; fun next() = entries[(ordinal + 1) % 3] }

/** One host's SSH session + terminal; core callbacks are hopped to the main thread. */
class TerminalController(private var host: Host, private val onPin: (String) -> Unit) {
    var phase by mutableStateOf<Phase>(Phase.Connecting); private set
    var title by mutableStateOf(""); private set
    /** Bumped per core update; the grid view redraws on change. */
    var frame by mutableIntStateOf(0); private set
    /** Seconds since mosh last heard the server; null when healthy. */
    var staleSeconds by mutableStateOf<UInt?>(null); private set
    var notice by mutableStateOf<String?>(null)
    var isMosh = false; private set
    var composing by mutableStateOf(false)
    var ctrl by mutableStateOf(Sticky.OFF)
    var alt by mutableStateOf(Sticky.OFF)

    var terminal: TerminalSession? = null; private set
    private var ssh: SshSession? = null
    private var cols: UShort = 80u
    private var rows: UShort = 24u
    private val main = Handler(Looper.getMainLooper())

    suspend fun connect() {
        phase = Phase.Connecting
        try {
            val s = SshSession.connect(host.target, KeystoreSigner.loadOrCreate())
            ssh = s
            val observer = Observer()
            if (host.useMosh) {
                try {
                    terminal = s.openMosh(cols, rows, host.startCommand, observer)
                    isMosh = true
                    s.disconnect(); ssh = null // mosh carries the session from here
                } catch (e: DonutException.Network) {
                    notice = "mosh unavailable, using SSH: ${e.detail}"
                }
            }
            if (terminal == null) {
                terminal = s.openTerminal(cols, rows, host.startCommand, observer)
                isMosh = false
            }
            phase = Phase.Live
        } catch (e: DonutException.HostKeyUnpinned) {
            phase = Phase.ConfirmPin(e.fingerprint)
        } catch (e: DonutException.HostKeyMismatch) {
            phase = Phase.PinMismatch(e.expected, e.got)
        } catch (e: DonutException.AuthRejected) {
            phase = Phase.Failed("The host refused this phone's key for ${e.user}. Add it to ~/.ssh/authorized_keys.")
        } catch (e: Exception) {
            phase = Phase.Failed(e.message ?: e.toString())
        }
    }

    suspend fun trust(fp: String) {
        host = host.copy(pin = fp)
        onPin(fp)
        connect()
    }

    suspend fun disconnect() {
        terminal?.end(); ssh?.disconnect()
        terminal = null; ssh = null; staleSeconds = null
    }

    /** Network changed or app resumed: mosh rebinds at once instead of waiting out the silence. */
    fun networkChanged() { if (isMosh) terminal?.roam() }

    fun resize(c: Int, r: Int) {
        if (c <= 0 || r <= 0 || (c.toUShort() == cols && r.toUShort() == rows)) return
        cols = c.toUShort(); rows = r.toUShort()
        runCatching { terminal?.resize(cols, rows) }
    }

    private fun consume(): KeyMods {
        val m = KeyMods(ctrl != Sticky.OFF, alt != Sticky.OFF, false)
        if (ctrl == Sticky.ONCE) ctrl = Sticky.OFF
        if (alt == Sticky.ONCE) alt = Sticky.OFF
        return m
    }

    fun key(k: TermKey, mods: KeyMods? = null) { runCatching { terminal?.sendKey(k, mods ?: consume()) } }

    fun type(text: String) {
        val m = consume()
        runCatching {
            when {
                (m.ctrl || m.alt) && text.length == 1 -> terminal?.sendKey(TermKey.Char(text), m)
                text == "\n" -> terminal?.sendKey(TermKey.Enter, m)
                else -> terminal?.sendText(text)
            }
        }
    }

    fun ctrlC() = key(TermKey.Char("c"), KeyMods(true, false, false))
    fun paste(text: String) { runCatching { terminal?.paste(text) } }
    fun insert(text: String) { runCatching { terminal?.insert(text) } }
    fun scroll(lines: Int) { terminal?.scroll(lines); frame++ }

    private inner class Observer : TerminalObserver {
        private val scheduled = AtomicBoolean(false)
        override fun onUpdate() {
            if (scheduled.compareAndSet(false, true)) main.post { scheduled.set(false); frame++ }
        }
        override fun onTitle(title: String) { main.post { this@TerminalController.title = title } }
        override fun onBell() {}
        override fun onConnection(staleSeconds: UInt?) { main.post { this@TerminalController.staleSeconds = staleSeconds } }
        override fun onExit(exitStatus: UInt?) {
            main.post { phase = Phase.Ended(exitStatus?.let { "exited $it" } ?: "connection closed") }
        }
    }
}
