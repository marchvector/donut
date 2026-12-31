package dev.donut

import android.os.Handler
import android.os.Looper
import kotlinx.coroutines.launch
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import uniffi.donut_ffi.AgentRow
import uniffi.donut_ffi.DonutException
import uniffi.donut_ffi.HcHub
import uniffi.donut_ffi.HubObserver
import uniffi.donut_ffi.SshSession

sealed interface HubPhase {
    data object Connecting : HubPhase
    data class ConfirmPin(val fingerprint: String) : HubPhase
    data object Live : HubPhase
    data class NoHc(val why: String) : HubPhase
    data class Failed(val why: String) : HubPhase
}

/** The herdr dashboard for one host: SSH + HcHub while the host screen is open. */
class HubController(private var host: Host, private val onPin: (String) -> Unit) {
    var phase by mutableStateOf<HubPhase>(HubPhase.Connecting); private set
    var agents by mutableStateOf<List<AgentRow>>(emptyList()); private set
    /** Bumped on every change of the hub's terminals, even one [agents] doesn't show (a label). */
    var changes by mutableStateOf(0L); private set
    var problem by mutableStateOf<String?>(null); private set
    private var ssh: SshSession? = null
    private var hub: HcHub? = null
    /** The live hub (the fleet view reads its table). */
    val hcHub: HcHub? get() = hub
    private val main = Handler(Looper.getMainLooper())

    /**
     * Every new SSH connection under the feed (the modules' capability probe runs on it, #71).
     * Called before hc is tried, so a host without hc is still probed.
     */
    var onConnected: ((SshSession) -> Unit)? = null

    private var started = false
    private var reconnecting = false
    private val scope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.Main)

    suspend fun start() {
        started = true
        phase = HubPhase.Connecting
        problem = null
        try {
            val s = SshSession.connect(host.target, KeystoreSigner.loadOrCreate())
            ssh = s
            onConnected?.invoke(s)
            try {
                hub = s.openHub(object : HubObserver {
                    override fun onAgentsChanged() { main.post { agents = hub?.agents() ?: emptyList(); changes++ } }
                    override fun onHubStatus(problem: String?) { main.post { status(problem) } }
                })
                agents = hub?.agents() ?: emptyList()
                phase = HubPhase.Live
                registerForPush()
            } catch (e: DonutException.Network) {
                phase = HubPhase.NoHc(e.detail)
            }
        } catch (e: DonutException.HostKeyUnpinned) {
            phase = HubPhase.ConfirmPin(e.fingerprint)
        } catch (e: Exception) {
            // Cancelled (the host closed mid-connect) is not a failure to show.
            if (e !is kotlinx.coroutines.CancellationException) phase = HubPhase.Failed(describe(e))
        }
        // Stopped while connecting (the host was closed): don't leave this connection running.
        if (!started) { hub?.stop(); ssh?.disconnect(); hub = null; ssh = null }
    }

    /**
     * Put this phone in the host's devices.json so its donut-notifier pushes here (#31). The route
     * is the id this app gave the host, so a push's tap can only open this host. Best effort: a
     * host without write access to ~/.config just won't push.
     */
    private suspend fun registerForPush() {
        val token = Push.token ?: return
        try {
            hub?.registerDevice("android", token, Push.label, Push.environment, host.id)
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (_: Exception) {
        }
    }

    suspend fun trust(fp: String) { host = host.copy(pin = fp); onPin(fp); start() }

    suspend fun stop() { started = false; hub?.stop(); ssh?.disconnect(); hub = null; ssh = null }

    /**
     * The core gives up on a closed SSH connection (it can't make a new one): we do, as iOS's
     * HubController does. Without this the host screen sat on "SSH connection closed" over a
     * stale list once the connection under the feed died (a NAT forgot it, the phone slept).
     */
    private fun status(p: String?) {
        problem = p
        if (p != null && ssh?.isClosed() == true) reconnect()
    }

    /** The app came back to the foreground: reconnect if the connection died while away. */
    fun resume() { if (started && ssh?.isClosed() == true) reconnect() }

    private fun reconnect() {
        if (!started || reconnecting) return
        reconnecting = true
        scope.launch {
            try {
                kotlinx.coroutines.delay(500)
                if (!started) return@launch
                hub?.stop(); ssh?.disconnect(); hub = null; ssh = null
                start()
            } finally { reconnecting = false }
        }
    }

    /** SFTP over the dashboard's own connection (the share target uploads images with it). */
    suspend fun openFiles(): uniffi.donut_ffi.RemoteFiles = ssh?.openFiles() ?: throw IllegalStateException("not connected")
    /** git on the host over the feed's connection (the Files and Changes modules, #75). */
    fun openGit(): uniffi.donut_ffi.HostGit = ssh?.takeIf { !it.isClosed() }?.let { uniffi.donut_ffi.HostGit(it) } ?: throw IllegalStateException("not connected")

    suspend fun peek(address: String): String =
        runCatching { hub?.readScreen(address, 60u) }.getOrNull() ?: "Couldn't read the screen."

    suspend fun transcript(address: String) = hub?.transcript(address, 80u) ?: emptyList()

    suspend fun changes(address: String) = hub?.changes(address) ?: throw IllegalStateException("not connected")

    suspend fun fileDiff(path: String) = hub?.fileDiff(path) ?: throw IllegalStateException("not connected")

    suspend fun layouts() = hub?.layouts() ?: throw IllegalStateException("not connected")

    suspend fun render(layoutId: String) = hub?.render(layoutId) ?: throw IllegalStateException("not connected")

    suspend fun readScreen(address: String, lines: UInt): String? = runCatching { hub?.readScreen(address, lines) }.getOrNull()

    /** The last [lines] non-blank screen lines, cleaned in the core (board and wall cards). */
    suspend fun screenTail(address: String, lines: UInt): String? = runCatching { hub?.screenTail(address, lines) }.getOrNull()
    /** A wall card's screen tail, throttled in the core to one read per terminal per 2 s. */
    suspend fun wallTail(address: String, lines: UInt) = hub?.wallTail(address, lines) ?: throw IllegalStateException("not connected")
    /** The prompt a blocked agent shows (#8); null = unsure, open the terminal. */
    suspend fun readPrompt(address: String) = runCatching { hub?.readPrompt(address) }.getOrNull()

    /** Throws DonutException with why nothing was sent (prompt changed, needs confirm…). */
    suspend fun answerPrompt(address: String, fingerprint: String, n: UByte, confirmed: Boolean) =
        hub?.answerPrompt(address, fingerprint, n, confirmed) ?: throw IllegalStateException("not connected")
    suspend fun templates() = hub?.templates() ?: throw IllegalStateException("not connected")

    suspend fun startAgent(spec: uniffi.donut_ffi.StartAgentSpec) = hub?.startAgent(spec) ?: throw IllegalStateException("not connected")

    fun attachCommand(address: String?): String = hub?.attachCommand(address) ?: "hc"

    // Focus mode (FocusScreen.kt): the pinned agent, quick replies and one-tap answers.
    fun pinned(address: String, name: String): AgentRow? = hub?.pinned(address, name)
    suspend fun sendReply(address: String, text: String, force: Boolean) =
        hub?.sendReply(address, text, force) ?: throw IllegalStateException("not connected")
    suspend fun pressKey(address: String, key: String) { hub?.pressKey(address, key) ?: throw IllegalStateException("not connected") }
    suspend fun choices(address: String) = hub?.choices(address) ?: emptyList()
    suspend fun answer(address: String, key: String, label: String) { hub?.answer(address, key, label) ?: throw IllegalStateException("not connected") }
}
