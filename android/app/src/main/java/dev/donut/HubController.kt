package dev.donut

import android.os.Handler
import android.os.Looper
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
    var problem by mutableStateOf<String?>(null); private set
    private var ssh: SshSession? = null
    private var hub: HcHub? = null
    /** The live hub (the fleet view reads its table). */
    val hcHub: HcHub? get() = hub
    private val main = Handler(Looper.getMainLooper())

    suspend fun start() {
        phase = HubPhase.Connecting
        try {
            val s = SshSession.connect(host.target, KeystoreSigner.loadOrCreate())
            ssh = s
            try {
                hub = s.openHub(object : HubObserver {
                    override fun onAgentsChanged() { main.post { agents = hub?.agents() ?: emptyList() } }
                    override fun onHubStatus(problem: String?) { main.post { this@HubController.problem = problem } }
                })
                agents = hub?.agents() ?: emptyList()
                phase = HubPhase.Live
            } catch (e: DonutException.Network) {
                phase = HubPhase.NoHc(e.message ?: "hc unavailable")
            }
        } catch (e: DonutException.HostKeyUnpinned) {
            phase = HubPhase.ConfirmPin(e.fingerprint)
        } catch (e: Exception) {
            phase = HubPhase.Failed(e.message ?: e.toString())
        }
    }

    suspend fun trust(fp: String) { host = host.copy(pin = fp); onPin(fp); start() }

    suspend fun stop() { hub?.close(); ssh?.close(); hub = null; ssh = null }

    suspend fun peek(address: String): String =
        runCatching { hub?.readScreen(address, 60u) }.getOrNull() ?: "Couldn't read the screen."

    suspend fun transcript(address: String) = hub?.transcript(address, 80u) ?: emptyList()

    suspend fun changes(address: String) = hub?.changes(address) ?: throw IllegalStateException("not connected")

    suspend fun fileDiff(path: String) = hub?.fileDiff(path) ?: throw IllegalStateException("not connected")

    suspend fun org() = hub?.org() ?: throw IllegalStateException("not connected")

    suspend fun spend(nowMs: Long, utcOffsetMinutes: Int) = hub?.spend(nowMs, utcOffsetMinutes) ?: throw IllegalStateException("not connected")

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
