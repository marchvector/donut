package dev.donut.modules.setup

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.donut.describe
import dev.donut.modules.ModulesController
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.donut_ffi.HostFacts
import uniffi.donut_ffi.SetupInputKind
import uniffi.donut_ffi.SetupInputValue
import uniffi.donut_ffi.SetupObserver
import uniffi.donut_ffi.SetupPlan
import uniffi.donut_ffi.SetupStepResult
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.setupCheckInputs
import uniffi.donut_ffi.setupPlan
import java.util.concurrent.atomic.AtomicBoolean

/**
 * One run of a guided setup action (#78), the twin of ios/Donut/Modules/Setup/SetupRun.swift: the
 * plan the core made for this host (exact commands), the person's inputs, and the steps' streamed
 * output, device code and results. Rust rebuilds each step from the action and the facts, so only
 * the plan's own commands can run. Secret inputs live only here and are cleared when the run ends.
 */
class SetupRun(action: String, val facts: HostFacts?) {
    sealed interface Phase {
        data object Editing : Phase
        data class Running(val step: Int) : Phase
        data object Rechecking : Phase
        data class Finished(val ok: Boolean) : Phase
    }

    val plan: SetupPlan = setupPlan(action, facts)
    val values = mutableStateMapOf<String, String>().apply { plan.inputs.forEach { put(it.key, it.defaultValue ?: "") } }
    var phase by mutableStateOf<Phase>(Phase.Editing); private set
    val lines = mutableStateListOf<String>()
    var deviceCode by mutableStateOf<String?>(null); private set
    val results = mutableStateMapOf<Int, SetupStepResult>()
    /** The first input the core refused: its key and why. */
    var inputProblem by mutableStateOf<Pair<String, String>?>(null); private set
    /** Why the run stopped, when it did not finish. */
    var problem by mutableStateOf<String?>(null); private set

    private var job: Job? = null
    private var observer: Obs? = null

    val isRunning get() = phase is Phase.Running || phase == Phase.Rechecking
    val sudoWantsPassword get() = results.values.any { it.sudoWantsPassword }

    private fun inputValues() = plan.inputs.map { SetupInputValue(it.key, values[it.key] ?: "") }

    /** Check the inputs with the core; false (and [inputProblem] set) when one is refused. */
    fun checkInputs(): Boolean {
        val bad = setupCheckInputs(plan.action, facts, inputValues())
        inputProblem = bad?.let { it.key to it.value }
        return bad == null
    }

    /** Run every step in order on [ssh], stopping at the first that fails, then probe again. */
    fun start(scope: CoroutineScope, ssh: SshSession, modules: ModulesController) {
        if (isRunning || !checkInputs()) return
        lines.clear(); results.clear(); deviceCode = null; problem = null
        val obs = Obs(this, scope)
        observer = obs
        val inputs = inputValues()
        job = scope.launch(Dispatchers.Main) {
            var ok = true
            for (i in plan.steps.indices) {
                phase = Phase.Running(i)
                append(listOf("$ ${plan.steps[i].title}"))
                try {
                    val r = ssh.runSetupStep(plan.action, facts, i.toUInt(), inputs, obs)
                    results[i] = r
                    if (!r.ok) { ok = false; problem = why(r); break }
                } catch (e: kotlinx.coroutines.CancellationException) {
                    obs.cancel(); throw e
                } catch (e: Exception) {
                    ok = false; problem = describe(e); break
                }
            }
            clearSecrets()
            phase = Phase.Rechecking
            modules.reprobe()
            // The probe runs on the controller's scope: wait for it to start and finish.
            delay(300)
            while (modules.probing) delay(200)
            phase = Phase.Finished(ok)
        }
    }

    fun cancel() { observer?.cancel() }

    /** Drop every secret the person typed (the run is over, or the screen went away). */
    fun clearSecrets() {
        plan.inputs.filter { it.kind == SetupInputKind.SECRET }.forEach { values[it.key] = "" }
    }

    internal fun append(new: List<String>) {
        lines.addAll(new)
        if (lines.size > MAX_LINES) lines.removeRange(0, lines.size - MAX_LINES)
    }

    internal fun gotDeviceCode(code: String) { deviceCode = code }

    companion object {
        /** Most lines kept on screen (the core already caps each step's output). */
        const val MAX_LINES = 2000
        /** The only page the device-code step opens (the core hands back GitHub's own). */
        const val DEVICE_URL = "https://github.com/login/device"

        fun why(r: SetupStepResult): String = when {
            r.cancelled -> "Stopped."
            r.timedOut -> "The host took too long; the command was stopped."
            r.sudoWantsPassword -> "sudo on the host wants a password, which donut never sends. Run the command in the host's Shell instead."
            r.exitCode != null -> "The command failed (exit status ${r.exitCode})."
            else -> "The connection closed before the command finished."
        }
    }

    /** The core's callbacks, on a core thread: hopped to the main thread. */
    private class Obs(private val run: SetupRun, private val scope: CoroutineScope) : SetupObserver {
        private val cancelled = AtomicBoolean(false)
        fun cancel() = cancelled.set(true)
        override fun onOutput(lines: List<String>) { scope.launch(Dispatchers.Main) { run.append(lines) } }
        override fun onDeviceCode(code: String, url: String) {
            // Only GitHub's page is ever opened; the code is shown as the core cleaned it.
            if (url != DEVICE_URL) return
            scope.launch(Dispatchers.Main) { run.gotDeviceCode(code) }
        }
        override fun isCancelled(): Boolean = cancelled.get()
    }
}
