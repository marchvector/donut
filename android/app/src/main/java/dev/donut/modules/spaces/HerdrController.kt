package dev.donut.modules.spaces

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.RadioButtonUnchecked
import androidx.compose.material.icons.filled.Sync
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import dev.donut.describe
import dev.donut.modules.ModuleAvailability
import dev.donut.modules.ModuleContext
import dev.donut.modules.ModulesController
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import uniffi.donut_ffi.HcHub
import uniffi.donut_ffi.HerdrFeed
import uniffi.donut_ffi.HerdrObserver
import uniffi.donut_ffi.HerdrPrefs
import uniffi.donut_ffi.HerdrSettings
import uniffi.donut_ffi.HerdrStatus
import uniffi.donut_ffi.HerdrView
import uniffi.donut_ffi.ModuleState
import uniffi.donut_ffi.herdrAge

/**
 * One host's herdr-app view for the Spaces, Agents, Tabs and Panes modules (#72 #73): the core's
 * `HerdrFeed` on the host's hc feed (the layout docs, git info, nest file, the agents), plus the
 * phone-local choices (space colours, folds, the selected space / tab / pane, zoom) saved on this
 * device only. The layout itself is read-only from here: starting a tab and pinning an agent are
 * the only writes, both through hc.
 */
class HerdrController private constructor(private val hostId: String, context: Context) {
    private val store = context.applicationContext.getSharedPreferences("donut", Context.MODE_PRIVATE)
    val prefs = HerdrPrefs(store.getString(key, null))
    /** Bumped whenever the feed or the phone-local choices change; views read it to redraw. */
    var version by mutableIntStateOf(0); private set
    /** The last action's failure (pin, new tab), shown until the next one. */
    var actionProblem by mutableStateOf<String?>(null)
    var starting by mutableStateOf(false); private set
    private var feed: HerdrFeed? = null
    private var feedHub: HcHub? = null
    /** The settings the modules last drew with (focus doesn't depend on them; the view needs some). */
    private var lastSettings: HerdrSettings? = null
    /** The focused terminal last handed to Files, Changes and Account. */
    var focused: String? = null; private set
    private val main = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private val key get() = "herdr.local.$hostId"

    companion object {
        private val all = HashMap<String, HerdrController>()

        /** One per host, shared by its four modules. */
        fun of(hostId: String, context: Context): HerdrController =
            all.getOrPut(hostId) { HerdrController(hostId, context) }

        /** Forget every host's controller (UI tests: the app's process outlives each test). */
        fun forgetAll() { all.values.forEach { it.feed?.stop() }; all.clear() }

        /** The modules' settings that shape the view (docs/MODULES.md). */
        fun settings(m: ModulesController) = HerdrSettings(
            spaceTabs = m.value("spaces", "space_tabs"), splitPanes = m.value("tabs", "split_panes"),
            sort = m.value("agents", "sort"), helpers = m.value("agents", "helpers"),
        )
    }

    /** The view now, starting the feed on the host's hc connection (again after a reconnect). Null until hc is connected. */
    fun view(ctx: ModuleContext): HerdrView? {
        @Suppress("UNUSED_VARIABLE") val v0 = version
        @Suppress("UNUSED_VARIABLE") val phase = ctx.hub.phase
        // The hub's terminals (a pin is a label: it changes no agent row, only this).
        @Suppress("UNUSED_VARIABLE") val changes = ctx.hub.changes
        val hub = ctx.hub.hcHub ?: return null
        if (feed == null || feedHub !== hub) {
            feed?.stop()
            feed = hub.herdr(object : HerdrObserver {
                override fun onHerdrChanged() { main.post { version++; syncFocus() } }
            })
            feedHub = hub
        }
        val s = settings(ctx.modules)
        lastSettings = s
        val v = feed?.view(prefs, s) ?: return null
        if (v.prefsChanged) save()
        // Not while composing: the folder and the card are read by other composables.
        if (v.focused != focused) main.post { syncFocus() }
        return v
    }

    /** A phone-local change: saved here, never sent to the host. */
    fun local(change: (HerdrPrefs) -> Unit) {
        change(prefs)
        save()
        version++
        syncFocus()
    }

    /**
     * Hands the core's focused terminal (`HerdrView.focused`: the picked agent, else the selected
     * pane's) to Files and Changes ([WorkingFolder]) and Account ([AccountController]) when it
     * changed. A session tapped in Account's list, or a folder picked in Files, holds until the
     * next pick here.
     */
    fun syncFocus() {
        val f = feed ?: return
        val s = lastSettings ?: return
        val now = f.view(prefs, s).focused
        if (now == focused) return
        focused = now
        dev.donut.modules.files.WorkingFolder.of(hostId).focus(now)
        dev.donut.modules.account.AccountController.of(hostId).focused = now
    }

    fun refresh() { feed?.refresh() }

    fun setPinned(address: String, pinned: Boolean) {
        val f = feed ?: return
        actionProblem = null
        scope.launch {
            try { f.setPinned(address, pinned) } catch (e: Exception) { actionProblem = describe(e) }
        }
    }

    /** Starts a shell or an agent as a new tab of [space] and selects it (pending until herdr-app adopts it). */
    fun newTab(space: String, agent: Boolean, prompt: String) {
        val f = feed ?: return
        if (starting) return
        starting = true
        actionProblem = null
        scope.launch {
            try {
                val t = f.newTab(space, agent, prompt)
                local { it.selectTab(t.spaceId, t.tabId) }
            } catch (e: Exception) {
                actionProblem = describe(e)
            } finally {
                starting = false
            }
        }
    }

    private fun save() { store.edit().putString(key, prefs.json()).apply() }
}

/** The controller for this module's host. */
@Composable
fun herdrOf(ctx: ModuleContext): HerdrController = HerdrController.of(ctx.host.id, LocalContext.current)

object Herdr {
    fun color(name: String?): Color = when (name) {
        "cyan" -> Color(0xFF26C6DA)
        "yellow" -> Color(0xFFFFCA28)
        "blue" -> Color(0xFF42A5F5)
        "magenta" -> Color(0xFFEC407A)
        "green" -> Color(0xFF66BB6A)
        "red" -> Color(0xFFEF5350)
        else -> Color.Gray
    }

    fun word(s: HerdrStatus?): String = when (s) {
        HerdrStatus.BLOCKED -> "needs you"
        HerdrStatus.DONE -> "done"
        HerdrStatus.WORKING -> "working"
        HerdrStatus.IDLE -> "idle"
        null -> ""
    }

    fun age(ms: ULong?): String = ms?.let { herdrAge(it, System.currentTimeMillis().toULong()) } ?: ""

    /** Why the view is empty, or null when there is something to show. */
    fun empty(v: HerdrView?): String? = when {
        v == null -> "Connecting to hc…"
        !v.loaded -> "Reading herdr-app's layout…"
        v.spaces.isEmpty() -> "No herdr-app layout on this host."
        else -> null
    }
}

/** A status as a small coloured icon (with its word for TalkBack). */
@Composable
fun HerdrStatusDot(status: HerdrStatus?) {
    if (status == null) return
    val (icon, tint) = when (status) {
        HerdrStatus.BLOCKED -> Icons.Filled.Warning to Color(0xFFFFA726)
        HerdrStatus.DONE -> Icons.Filled.CheckCircle to Color(0xFF66BB6A)
        HerdrStatus.WORKING -> Icons.Filled.Sync to Color(0xFF42A5F5)
        HerdrStatus.IDLE -> Icons.Filled.RadioButtonUnchecked to MaterialTheme.colorScheme.onSurfaceVariant
    }
    Icon(icon, contentDescription = Herdr.word(status), tint = tint, modifier = Modifier.size(14.dp))
}

/**
 * The problem, still-loading or empty line the modules show above (or instead of) their rows.
 * With the module's context it also says why the host can't show it (greyed hint and Set up), in
 * place of a "Connecting to hc…" that would never end.
 */
@Composable
fun HerdrNotice(view: HerdrView?, c: HerdrController, ctx: ModuleContext? = null) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val warn = Color(0xFFFFA726)
    Column {
        if (ctx != null) ModuleAvailability(ctx)
        Herdr.empty(view)?.takeIf { ctx?.status?.state != ModuleState.UNAVAILABLE }?.let { Text(it, color = dim, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.testTag("herdr.empty")) }
        view?.problem?.let { Text(it, color = warn, style = MaterialTheme.typography.bodySmall, modifier = Modifier.testTag("herdr.problem")) }
        c.actionProblem?.let { Text(it, color = warn, style = MaterialTheme.typography.bodySmall, modifier = Modifier.testTag("herdr.actionProblem")) }
    }
}
