package dev.donut

import android.graphics.Bitmap
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Play Store screenshots (#56), the twin of ios/DonutUITests/StoreScreenshots.swift: the hero
 * screens, each in every appearance asked for, written as PNGs to
 * `[DEVICE_OUT]/<appearance>/<NN-name>.png` (/data/local/tmp: Gradle uninstalls the app, and its
 * files with it, when the run ends). scripts/store-screenshots.sh pulls and removes them.
 *
 * Runs only in the `store` scenario, or with the `donutStoreShots=1` instrumentation argument
 * against any other. Screenshots of a debug test run are allowed past FLAG_SECURE the same way
 * as SnapshotUITests' goldens: the launch passes [TestHooks.ALLOW_SCREENSHOTS] (a release build
 * ignores it).
 *
 * Instrumentation arguments: `donutStoreAppearances` (`light,dark`, the default, or one),
 * `donutStoreChatAgent` (whose chat transcript is shot, default `t1`), `donutStoreHostName`
 * (the saved host's name on screen, default `devbox`).
 *
 * Appearance is the system night mode (`cmd uimode night`), put back afterwards. The app pins its
 * dark scheme, so `light` differs only in the system bars; it is shot anyway so both stores'
 * sets line up.
 */
@RunWith(AndroidJUnit4::class)
class StoreScreenshotsUITests : DonutTest() {
    companion object {
        const val DEVICE_OUT = "/data/local/tmp/donut-store-shots"
    }

    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private val outRoot: File get() = File(instrumentation.targetContext.getExternalFilesDir(null), "store-shots")
    private val storeHostName get() = arg("donutStoreHostName") ?: "devbox"
    private val chatAgent get() = arg("donutStoreChatAgent") ?: "t1"
    private val appearances: List<String>
        get() = (arg("donutStoreAppearances") ?: "light,dark").lowercase().split(',').map { it.trim() }
            .filter { it == "light" || it == "dark" }.ifEmpty { listOf("light", "dark") }

    override fun runsInThisScenario(): Boolean =
        testName.methodName.startsWith("testStore") && (scenario == "store" || arg("donutStoreShots") == "1")

    private var savedNight: String? = null

    @After fun restoreNight() { savedNight?.let { deviceShell("cmd uimode night $it") } }

    /** The one saved host, under its store name and a generic user (testsshd accepts any user). */
    private fun storeSeed(): String = JSONArray().put(
        JSONObject().put("id", hostId).put("name", storeHostName).put("host", serverHost)
            .put("port", arg("donutPort")!!.toInt()).put("user", "demo")
            .put("pin", arg("donutPin") ?: JSONObject.NULL).put("useMosh", true),
    ).toString()

    /** Relaunch in [look] with the store host, opening `donut://host/<id>/<route>` (`""`: the host screen). */
    private fun storeLaunch(look: String, route: String?) {
        if (savedNight == null) savedNight = Regex("Night mode: (\\w+)").find(deviceShell("cmd uimode night"))?.groupValues?.get(1) ?: "no"
        deviceShell("cmd uimode night ${if (look == "dark") "yes" else "no"}")
        val link = route?.let { "donut://host/$hostId" + if (it.isEmpty()) "" else "/$it" }
        launch(storeSeed(), mapOf(TestHooks.ALLOW_SCREENSHOTS to "1"), link)
    }

    /** Write [rel] under the app's files, then copy it to [DEVICE_OUT] as the shell user; why not, or null. */
    private fun savePng(rel: String, bmp: Bitmap): String? = runCatching {
        val f = File(outRoot, rel)
        f.parentFile?.mkdirs()
        f.outputStream().use { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
        val dst = "$DEVICE_OUT/$rel"
        deviceShell("mkdir -p ${dst.substringBeforeLast('/')}")
        deviceShell("cp ${f.absolutePath} $dst")
        if (deviceShell("ls $dst").trim() != dst) error("couldn't copy ${f.absolutePath} to $dst")
        null
    }.getOrElse { "can't save $rel: $it" }

    /** A screenshot once two in a row agree (animations done, the feed's first events in). */
    private fun settledScreenshot(): Bitmap? {
        // Gboard's "Keyboard font size updated [OK]" bar, if an earlier run left one: dismiss it.
        runCatching {
            androidx.test.uiautomator.UiDevice.getInstance(instrumentation)
                .findObject(androidx.test.uiautomator.By.pkg(java.util.regex.Pattern.compile("com\\.google\\.android\\.inputmethod.*")).text("OK"))
                ?.click()
        }
        var last: Bitmap? = null
        var shot: Bitmap? = null
        for (i in 0 until 10) {
            compose.waitForIdle()
            Thread.sleep(600)
            val s = instrumentation.uiAutomation.takeScreenshot() ?: continue
            shot = s
            val prev = last
            if (prev != null && prev.sameAs(s)) break
            last = s
        }
        return shot
    }

    /** Shoot [name] in every appearance: [open] gets it on screen (true once there). */
    private fun storeShot(name: String, open: (String) -> Boolean) {
        val problems = mutableListOf<String>()
        for (look in appearances) {
            val reached = runCatching { open(look) }.getOrDefault(false)
            if (!reached) { problems += "$look: $name not reached; screen: ${screen().take(600)}"; continue }
            val bmp = settledScreenshot()
            if (bmp == null) { problems += "$look: $name: no screenshot (FLAG_SECURE? the launch passes DONUT_ALLOW_SCREENSHOTS)"; continue }
            savePng("$look/$name.png", bmp)?.let { problems += "$look: $name: $it" }
        }
        assertTrue("store screenshots:\n" + problems.joinToString("\n"), problems.isEmpty())
    }

    // ---- helpers

    private val anyAnswer = SemanticsMatcher("a one-tap answer (answer-…)") {
        it.config.getOrNull(SemanticsProperties.TestTag)?.startsWith("answer-") == true
    }

    /** The host screen is up (agents, Needs you or its shell section), then its first events. */
    private fun hostUp(): Boolean = runCatching {
        waitFor("the host screen never came up", 20_000) {
            listOf("Shell", "Needs you", "Agents").any { exists(hasText(it)) } || exists(hasText("No herdr on this host", substring = true))
        }
        Thread.sleep(1_500)
    }.isSuccess

    private fun ok(block: () -> Unit): Boolean = runCatching(block).isSuccess

    /** Host screen → Layouts → [layout] from the picker, settled. */
    private fun openLayout(layout: String, ready: () -> Boolean): Boolean = hostUp() && ok {
        assertTrue("no Layouts", reveal(hasText("Layouts") and hasClickActionOrParent(), 30_000))
        compose.onAllNodes(hasText("Layouts") and hasClickActionOrParent())[0].performClick()
        waitTag("layout-picker", 20_000)
        waitFor("no $layout in the layout menu", 15_000) {
            if (!exists(hasText(layout) and hasClickAction())) runCatching { compose.onNodeWithTag("layout-picker").performClick() }
            exists(hasText(layout) and hasClickAction())
        }
        compose.onAllNodes(hasText(layout) and hasClickAction())[0].performClick()
        waitFor("$layout never came up", 20_000, ok = ready)
        Thread.sleep(2_000)
    }

    // ---- the screens (NN- orders them in the listing; keep store/screenshots/captions.json in step)

    /** The dashboard: Needs you, with a one-tap answer on screen. */
    @Test fun testStore01NeedsYou() = storeShot("01-needs-you") { look ->
        storeLaunch(look, "")
        hostUp() && reveal(anyAnswer, 20_000) && ok { Thread.sleep(1_000) }
    }

    /** A live shell over mosh, with the key bar, focused. */
    @Test fun testStore02Terminal() = storeShot("02-terminal") { look ->
        storeLaunch(look, "shell")
        ok {
            waitFor("the shell drew nothing", 30_000) { !terminalText().isNullOrBlank() }
            settleTerminal()
            activity!!.onActivity { a -> findTerminal(a.window.decorView)?.requestFocus() }
            waitFor("the terminal never took focus", 10_000) {
                var f = false; activity!!.onActivity { a -> f = findTerminal(a.window.decorView)?.isFocused == true }; f
            }
            // Once the screen's text stops changing (the scenario's shell may still be printing).
            var last = ""
            for (i in 0 until 10) {
                val now = terminalText() ?: ""
                if (now == last) break
                last = now
                Thread.sleep(1_000)
            }
        }
    }

    @Test fun testStore03Kanban() = storeShot("03-kanban") { look ->
        storeLaunch(look, "")
        openLayout("Kanban") { exists(hasTestTag("layout-board")) }
    }

    // Every card's screen read ("…" is a card still loading).
    @Test fun testStore04Wall() = storeShot("04-wall") { look ->
        storeLaunch(look, "")
        openLayout("Wall") { exists(hasTestTag("wall")) && compose.onAllNodes(hasText("…"), useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }
    }

    /** An agent's chat transcript (the `chat/<address>` route). */
    @Test fun testStore05Chat() = storeShot("05-chat") { look ->
        storeLaunch(look, "chat/$chatAgent")
        ok { waitTag("chat.screen", 30_000); Thread.sleep(2_500) }
    }

    @Test fun testStore06Files() = storeShot("06-files") { look ->
        storeLaunch(look, "files")
        ok {
            // The files screen (its Upload button can sit in the ⋮ menu in a tablet's narrow pane).
            waitTag("files.screen", 30_000)
            // Into the repo: the home folder lists testsshd's own bookkeeping files.
            waitText("quillfern-web", 20_000)
            compose.onAllNodes(hasText("quillfern-web") and hasClickActionOrParent())[0].performClick()
            waitText("package.json", 20_000)
            Thread.sleep(1_500)
        }
    }

    @Test fun testStore07Company() = storeShot("07-company") { look ->
        storeLaunch(look, "company")
        ok {
            Thread.sleep(1_000) // past the host screen (its "Company" row) to the org's own screen
            waitFor("the org never loaded", 30_000) { exists(hasText("Company")) && !exists(hasText("Loading org…")) }
            Thread.sleep(2_000)
        }
    }
}
