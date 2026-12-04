package dev.donut

import android.content.Intent
import android.util.Base64
import android.view.View
import android.view.ViewGroup
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.rules.TestName

/**
 * End-to-end: the real app on an emulator against tools/testsshd (fake hc, SFTP sandbox, real
 * mosh-server, loopback port forwards), the Android twin of ios/DonutUITests. Run with
 * scripts/android-ui-tests.sh, which passes the server as instrumentation arguments.
 *
 * Scenario gating as on iOS: `testIn<Scenario>…` (CamelCase: testInNeedsYou… → needs-you) runs
 * only against that scenario; every other test is a `default` test.
 */
abstract class DonutTest {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val testName = TestName()

    val hostId = "11111111-2222-3333-4444-555555555555"
    val hostName = "testsshd (dev)"
    private val args get() = InstrumentationRegistry.getArguments()
    val scenario: String get() = args.getString("donutScenario") ?: "default"
    /** The Mac's loopback as the emulator sees it. */
    val serverHost: String get() = args.getString("donutHost") ?: "10.0.2.2"
    val httpPort: Int get() = args.getString("donutHttpPort")?.toIntOrNull() ?: 8765
    /**
     * This scenario's testsshd sandbox: its absolute path on the Mac, which is also the SFTP
     * home the app sees. The emulator can't touch the Mac's disk, so a test that changes the
     * sandbox mid-test (the symlink swap) does it over its own SFTP connection under this path.
     */
    val sandbox: String? get() = args.getString("donutSandbox")?.takeIf { it.isNotEmpty() }
    /** An instrumentation argument (scripts/android-ui-tests.sh passes them). */
    fun arg(name: String): String? = args.getString(name)?.takeIf { it.isNotEmpty() }
    var activity: ActivityScenario<MainActivity>? = null

    /** The fleet manifest (tools/testsshd/fleet.sh): [{name, port, pin, presented, flags}]. */
    val manifest: List<JSONObject> by lazy {
        val b = args.getString("donutManifest") ?: return@lazy emptyList()
        val arr = JSONArray(String(Base64.decode(b, Base64.DEFAULT)))
        (0 until arr.length()).map { arr.getJSONObject(it) }
    }

    data class Server(val port: Int, val pin: String?, val presented: String?)

    fun fleetServer(name: String): Server? = manifest.firstOrNull { it.getString("name") == name }?.let {
        Server(it.getInt("port"), it.optString("pin").takeUnless { _ -> it.isNull("pin") }, it.optString("presented").takeUnless { _ -> it.isNull("presented") })
    }

    /** A fleet server, or the test is skipped (run with --fleet). */
    fun requireFleet(name: String): Server {
        val s = fleetServer(name)
        assumeTrue("needs the fleet's $name server (scripts/android-ui-tests.sh --fleet)", s != null)
        return s!!
    }

    private fun camel(s: String) = s.split('-', '#').joinToString("") { it.replaceFirstChar(Char::uppercase) }

    open fun runsInThisScenario(): Boolean {
        val m = testName.methodName
        if (m.startsWith("testIn")) return m.startsWith("testIn" + camel(scenario))
        return scenario == "default"
    }

    @Before fun setUp() {
        assumeTrue("not a $scenario scenario test", runsInThisScenario())
        val port = args.getString("donutPort")
        val pin = args.getString("donutPin")
        if (port == null || pin == null) fail("run via scripts/android-ui-tests.sh (needs donutPort / donutPin)")
        start(seed(port!!.toInt(), pin))
    }

    /** What each test starts from: MainActivity with [seed]'s host. ShareUITests launches its own. */
    open fun start(seed: String) = launch(seed)

    @After fun tearDown() { activity?.close(); activity = null }

    fun hostJson(name: String = hostName, port: Int, pin: String?, useMosh: Boolean = true, id: String = hostId, host: String = serverHost) =
        JSONObject().put("id", id).put("name", name).put("host", host).put("port", port).put("user", "tyler")
            .put("pin", pin ?: JSONObject.NULL).put("useMosh", useMosh)

    /** The one saved host the app starts with ("testsshd (dev)", so openHost finds it). */
    fun seed(port: Int, pin: String?, useMosh: Boolean = true) = JSONArray().put(hostJson(port = port, pin = pin, useMosh = useMosh)).toString()

    /**
     * (Re)launch MainActivity with these hosts and the test hooks (no lock, no stale focus pin,
     * no notification prompt); with [link], as a `donut://` link would open it (ACTION_VIEW with
     * the link as its data); with [action], an intent of that action (a push's tap);
     * [flags] are added to the launch intent (Recents' FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY).
     */
    fun launch(seed: String?, extra: Map<String, String> = emptyMap(), link: String? = null, flags: Int = 0,
               action: String? = null) {
        activity?.close()
        val intent = Intent(ApplicationProvider.getApplicationContext(), MainActivity::class.java)
            .putExtra(TestHooks.NO_LOCK, "1")
            .putExtra(TestHooks.NO_PUSH, "1")
            .addFlags(flags)
        action?.let { intent.setAction(it) }
        link?.let { intent.setAction(Intent.ACTION_VIEW).setData(android.net.Uri.parse(it)) }
        seed?.let { intent.putExtra(TestHooks.SEED_HOSTS, it) }
        intent
            .putExtra(TestHooks.CLEAR_FOCUS, "1")
        extra.forEach { (k, v) -> intent.putExtra(k, v) }
        activity = ActivityScenario.launch(intent)
    }

    // ---- finding things

    /** In the merged tree, or the unmerged one (a test tag inside a merged row, such as a ListItem). */
    fun exists(m: SemanticsMatcher) =
        compose.onAllNodes(m).fetchSemanticsNodes().isNotEmpty() ||
            compose.onAllNodes(m, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

    private val device by lazy { UiDevice.getInstance(InstrumentationRegistry.getInstrumentation()) }

    /**
     * A loaded emulator (a busy Mac) sometimes shows "System UI isn't responding" over the app:
     * say Wait, as a person would. Only the system's own ANR dialog, never the app's.
     */
    fun dismissSystemAnr() {
        runCatching { device.findObject(By.res("android:id/aerr_wait"))?.click() }
    }

    fun waitFor(what: String, timeoutMs: Long = 15_000, detail: () -> String = { "" }, ok: () -> Boolean) {
        val end = System.currentTimeMillis() + timeoutMs
        var n = 0
        while (System.currentTimeMillis() < end) {
            compose.waitForIdle()
            if (runCatching(ok).getOrDefault(false)) return
            if (++n % 10 == 0) dismissSystemAnr()
            Thread.sleep(200)
        }
        if (runCatching(ok).getOrDefault(false)) return
        if (InstrumentationRegistry.getArguments().getString("donutStacks") == "1") {
            Thread.getAllStackTraces().forEach { (t, st) ->
                android.util.Log.i("DONUTSTACK", "${t.name}:\n" + st.joinToString("\n") { "  at $it" })
            }
        }
        fail("$what (after ${timeoutMs / 1000}s)${detail()}; screen: ${screen()}")
    }

    fun waitText(text: String, timeoutMs: Long = 30_000, substring: Boolean = false) =
        waitFor("never showed \"$text\"", timeoutMs) { exists(hasText(text, substring = substring)) }

    fun waitTag(tag: String, timeoutMs: Long = 15_000) = waitFor("no $tag", timeoutMs) { exists(hasTestTag(tag)) }

    fun waitGone(m: SemanticsMatcher, what: String, timeoutMs: Long = 10_000) = waitFor(what, timeoutMs) { !exists(m) }

    /**
     * Wait for a node, scrolling the screen's lists to it when it isn't composed yet (a lazy list
     * only creates the rows on screen, and Needs you pushes Shell and friends below the fold).
     */
    fun reveal(m: SemanticsMatcher, timeoutMs: Long = 30_000): Boolean {
        val end = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < end) {
            if (exists(m)) {
                runCatching { compose.onAllNodes(m)[0].performScrollTo() }
                return true
            }
            for (list in compose.onAllNodes(hasScrollToNodeAction()).fetchSemanticsNodes().indices) {
                if (runCatching { compose.onAllNodes(hasScrollToNodeAction())[list].performScrollToNode(m) }.isSuccess) return true
            }
            Thread.sleep(250)
        }
        return exists(m)
    }

    fun tap(m: SemanticsMatcher, what: String, timeoutMs: Long = 30_000) {
        assertTrue("missing $what", reveal(m, timeoutMs))
        compose.onAllNodes(m)[0].performClick()
    }

    /** Tap a list row or button by its exact text. */
    fun tapCell(label: String, timeoutMs: Long = 30_000) = tap(hasText(label) and hasClickActionOrParent(), label, timeoutMs)

    fun tapTag(tag: String, timeoutMs: Long = 30_000) = tap(hasTestTag(tag), tag, timeoutMs)

    /** The text of every node matching [m], merged (a row's whole text). */
    fun textsOf(m: SemanticsMatcher): List<String> = compose.onAllNodes(m).fetchSemanticsNodes()
        .ifEmpty { compose.onAllNodes(m, useUnmergedTree = true).fetchSemanticsNodes() }.map { n ->
        (n.config.getOrNull(SemanticsProperties.Text)?.joinToString(" ") { it.text } ?: "") + " " +
            (n.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString(" ") ?: "") + " " +
            (n.config.getOrNull(SemanticsProperties.EditableText)?.text ?: "")
    }

    /** What is on screen, for failure messages. */
    fun screen(): String = runCatching {
        compose.onAllNodes(hasText("", substring = true) or hasContentDescription("", substring = true))
            .fetchSemanticsNodes().map { n ->
                ((n.config.getOrNull(SemanticsProperties.Text)?.map { it.text } ?: emptyList()) +
                    (n.config.getOrNull(SemanticsProperties.ContentDescription) ?: emptyList())).joinToString(" ")
            }.filter { it.isNotBlank() }.joinToString(" | ").take(4000)
    }.getOrDefault("?")

    /** The system back key, to whichever window has focus (a bottom sheet closes on it). */
    fun pressBack() { device.pressBack(); compose.waitForIdle() }

    fun back() { activity!!.onActivity { it.onBackPressedDispatcher.onBackPressed() }; compose.waitForIdle() }

    // ---- hosts and the terminal

    fun openHost(name: String = hostName) {
        dismissSystemAnr()
        waitText(name, 10_000)
        compose.onAllNodes(hasText(name) and hasClickActionOrParent())[0].performClick()
    }

    /** The terminal's screen text: TerminalGridView's content description (one line per row). */
    fun terminalText(): String? {
        var out: String? = null
        activity!!.onActivity { a -> out = findTerminal(a.window.decorView)?.contentDescription?.toString() }
        return out
    }

    private fun findTerminal(v: View): TerminalGridView? {
        if (v is TerminalGridView && v.isShown) return v
        if (v is ViewGroup) for (i in 0 until v.childCount) findTerminal(v.getChildAt(i))?.let { return it }
        return null
    }

    /** Every terminal view in the window, for failure messages (shown, size, text). */
    fun terminalViews(): String {
        val out = mutableListOf<String>()
        fun walk(v: View) {
            if (v is TerminalGridView) out += "[shown=${v.isShown} ${v.width}x${v.height}: ${v.contentDescription?.toString()?.trimEnd()?.takeLast(300)}]"
            if (v is ViewGroup) for (i in 0 until v.childCount) walk(v.getChildAt(i))
        }
        activity!!.onActivity { walk(it.window.decorView) }
        return out.joinToString(" ").ifEmpty { "(no terminal view)" }
    }

    fun waitTerminal(needle: String, timeoutMs: Long = 30_000) =
        waitFor("terminal never showed \"$needle\"", timeoutMs, { "; had: ${terminalViews()}" }) {
            terminalText()?.contains(needle) == true
        }

    /**
     * Wait until the terminal view's size has held for a second (the soft keyboard has finished
     * coming up). Keys typed while the IME is still binding to a new view arrive out of order
     * ("after" came through as "afrte" right after a recreate).
     */
    fun settleTerminal() {
        var last = -1; var since = System.currentTimeMillis()
        waitFor("the terminal never settled", 10_000) {
            var h = -1
            activity!!.onActivity { a -> h = findTerminal(a.window.decorView)?.height ?: -1 }
            if (h != last) { last = h; since = System.currentTimeMillis() }
            h > 0 && System.currentTimeMillis() - since > 1_000
        }
    }

    /**
     * Type as a hardware keyboard would, into the focused terminal (its onKeyDown). Only once the
     * window has focus and the IME is bound to the terminal: keys injected while the IME is still
     * (re)binding, as after a resume or a recreate, are dropped or reordered by the framework.
     */
    fun typeInTerminal(text: String) {
        activity!!.onActivity { a -> findTerminal(a.window.decorView)?.requestFocus() }
        waitFor("the terminal never got keyboard focus", 10_000) {
            var ready = false
            activity!!.onActivity { a ->
                val v = findTerminal(a.window.decorView)
                val imm = a.getSystemService(android.view.inputmethod.InputMethodManager::class.java)
                ready = v != null && v.hasWindowFocus() && v.isFocused && imm.isActive(v)
            }
            ready
        }
        InstrumentationRegistry.getInstrumentation().sendStringSync(text)
    }

    fun openShell() {
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
    }

    /**
     * Long-press an agent row to peek (its chat or screen in a sheet). Rows above it still grow
     * while their one-tap answers load, so a press can land on a moving row: press again until the
     * sheet is up.
     */
    fun peek(name: String) {
        val row = hasText(name) and hasClickAction()
        assertTrue("no $name row", reveal(row, 30_000))
        val sheet = hasTestTag("peek.sheet")
        repeat(3) {
            compose.onAllNodes(row)[0].performTouchInput { longClick() }
            val end = System.currentTimeMillis() + 5_000
            while (System.currentTimeMillis() < end) { if (exists(sheet)) return; Thread.sleep(200) }
            reveal(row, 5_000)
        }
        fail("long-pressing $name never opened its peek sheet; screen: ${screen()}")
    }

    // ---- agent rows

    /** An agent's row on the host screen (the merged ListItem: its name, then its state line). */
    fun agentRow(name: String) = hasText(name) and hasClickAction()

    /** The row's whole text ("builder working", "builder blocked · question"), or "" when it isn't composed. */
    fun rowText(name: String): String = runCatching { textsOf(agentRow(name)).firstOrNull() }.getOrNull()?.trim() ?: ""

    /** A shell command on the device as the shell user (font scale, trim memory, night mode). */
    fun deviceShell(cmd: String): String {
        val pfd = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(cmd)
        return android.os.ParcelFileDescriptor.AutoCloseInputStream(pfd).bufferedReader().use { it.readText() }
    }

    /** The host screen is live: Needs you and acme-eng-lead are listed. */
    fun assertHubLive(timeoutMs: Long = 30_000) {
        assertTrue("hub isn't live", reveal(hasText("Needs you"), timeoutMs))
        assertTrue("no acme-eng-lead row", reveal(hasText("acme-eng-lead"), timeoutMs))
    }
}

/** The node or (in the unmerged tree) its row is clickable. */
fun hasClickActionOrParent() = hasClickAction() or hasAnyAncestor(hasClickAction())
