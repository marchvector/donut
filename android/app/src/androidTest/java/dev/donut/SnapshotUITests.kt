package dev.donut

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.Build
import android.view.View
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.donut.SnapshotDiff.PxRect
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Screenshot regression (#27 #29), the twin of ios/DonutUITests/SnapshotUITests.swift: every main
 * screen × scenario × dark/light × small/large text, compared by [SnapshotDiff] with the goldens
 * in android/app/src/androidTest/assets/goldens/<device>/ (packed into the test APK).
 *
 * Runs only when scripts/android-ui-tests.sh passes `donutSnapshotMode` (`--snapshots`: compare,
 * `--record-goldens` / scripts/android-update-goldens.sh: record) and only in [snapshotScenarios].
 *
 * - **Variants:** `dark-*` / `light-*` is the system night mode (`cmd uimode night`; the app pins
 *   its dark scheme, so they differ only in system UI, which still guards against a screen that
 *   starts following the system by accident), `*-small` / `*-large` the font scale (0.85 / 2.0,
 *   the largest the settings offer). Both are put back afterwards.
 * - **Tolerance:** a pixel differs when a channel is more than 16/255 off; a screen fails when more
 *   than 0.2 % of its pixels differ, or its size changed. The status and navigation bars and the
 *   IME are masked, and so is text that depends on the clock or the run (ages, "bytes", the
 *   server's `10.0.2.2:<port>`). Masks may hide at most 25 % of the rest.
 * - A device with no golden folder is skipped (record one first); inside a recorded set, a screen
 *   without a golden, or one that has a golden but can't be reached, fails.
 * - Record mode writes `record/<device>/<name>.png`, and a failed compare golden / actual / diff
 *   PNGs and a `.txt` in `out/`, under [DEVICE_OUT] (/data/local/tmp: Gradle uninstalls the app,
 *   and its files with it, when the run ends). The scripts pull it and then remove it.
 */
@RunWith(AndroidJUnit4::class)
class SnapshotUITests : DonutTest() {
    companion object {
        val snapshotScenarios = setOf("default", "empty", "big-org", "needs-you", "hostile", "multi-host#gamma")
        /** (screen, scenario) pairs that legitimately have no screen: gamma has no hc. */
        val expectedAbsent = setOf("company.multi-host#gamma", "spend.multi-host#gamma", "kanban.multi-host#gamma", "wall.multi-host#gamma")
        /** Where results survive the app's uninstall (the shell user copies them there). */
        const val DEVICE_OUT = "/data/local/tmp/donut-snapshots"
        private val volatileText = Regex("""(?s).*(\bago\b|\bbytes\b|10\.0\.2\.2:[0-9]+|127\.0\.0\.1:[0-9]+|localhost:[0-9]+).*""")
    }

    private val mode get() = arg("donutSnapshotMode")
    private val recording get() = mode == "record"
    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private val deviceKey = SnapshotDiff.deviceKey(Build.MODEL, Build.VERSION.SDK_INT)
    private val goldenDir get() = "goldens/$deviceKey"
    private val outRoot: File get() = File(instrumentation.targetContext.getExternalFilesDir(null), "snapshots")

    override fun runsInThisScenario(): Boolean =
        testName.methodName.startsWith("testSnapshot") && (mode == "compare" || mode == "record") && scenario in snapshotScenarios

    data class Variant(val dark: Boolean, val largeText: Boolean)
    private val variants = listOf(false, true).flatMap { d -> listOf(false, true).map { Variant(d, it) } }

    private var savedFontScale: String? = null
    private var savedNight: String? = null

    @After fun restoreDisplay() {
        savedFontScale?.let { deviceShell("settings put system font_scale $it") }
        savedNight?.let { deviceShell("cmd uimode night $it") }
    }

    private fun applyVariant(v: Variant) {
        if (savedFontScale == null) savedFontScale = deviceShell("settings get system font_scale").trim().takeIf { it.toFloatOrNull() != null } ?: "1.0"
        if (savedNight == null) savedNight = Regex("Night mode: (\\w+)").find(deviceShell("cmd uimode night"))?.groupValues?.get(1) ?: "no"
        deviceShell("settings put system font_scale ${if (v.largeText) "2.0" else "0.85"}")
        deviceShell("cmd uimode night ${if (v.dark) "yes" else "no"}")
        // A fresh activity, with the server's one host, under the new configuration.
        launch(seed(arg("donutPort")!!.toInt(), arg("donutPin")), mapOf(TestHooks.ALLOW_SCREENSHOTS to "1"))
        waitFor("the font scale didn't apply", 10_000) {
            var scale = 0f
            activity!!.onActivity { scale = it.resources.configuration.fontScale }
            kotlin.math.abs(scale - (if (v.largeText) 2.0f else 0.85f)) < 0.01f
        }
    }

    private fun goldenExists(name: String) = runCatching { instrumentation.context.assets.list(goldenDir)?.contains("$name.png") == true }.getOrDefault(false)
    private fun deviceHasGoldens() = runCatching { !instrumentation.context.assets.list(goldenDir).isNullOrEmpty() }.getOrDefault(false)

    private fun loadGolden(name: String): SnapshotDiff.Image? = runCatching {
        instrumentation.context.assets.open("$goldenDir/$name.png").use { BitmapFactory.decodeStream(it) }?.toImage()
    }.getOrNull()

    private fun Bitmap.toImage(): SnapshotDiff.Image {
        val b = if (config == Bitmap.Config.ARGB_8888) this else copy(Bitmap.Config.ARGB_8888, false)
        val px = IntArray(b.width * b.height)
        b.getPixels(px, 0, b.width, 0, 0, b.width, b.height)
        return SnapshotDiff.Image(b.width, b.height, px)
    }

    /** Write [rel] under the app's files, then copy it to [DEVICE_OUT] as the shell user; why not, or null. */
    private fun save(rel: String, write: (File) -> Unit): String? = runCatching {
        val f = File(outRoot, rel)
        f.parentFile?.mkdirs()
        write(f)
        val dst = "$DEVICE_OUT/$rel"
        deviceShell("mkdir -p ${dst.substringBeforeLast('/')}")
        deviceShell("cp ${f.absolutePath} $dst")
        if (deviceShell("ls $dst").trim() != dst) error("couldn't copy ${f.absolutePath} to $dst")
        null
    }.getOrElse { "can't save $rel: $it" }

    private fun savePng(rel: String, img: SnapshotDiff.Image) = save(rel) { f ->
        val bmp = Bitmap.createBitmap(img.pixels, img.width, img.height, Bitmap.Config.ARGB_8888)
        f.outputStream().use { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    /**
     * Run [screen] in every variant: relaunch with its font scale and night mode, [open] it (true
     * once it's on screen), then compare or record. Problems are collected so one bad variant
     * doesn't hide the other three.
     */
    private fun snapshot(screen: String, open: () -> Boolean) {
        if (!recording) assumeTrue("no goldens for $deviceKey (scripts/android-update-goldens.sh records them)", deviceHasGoldens())
        val problems = mutableListOf<String>()
        for (v in variants) {
            val name = SnapshotDiff.goldenName(screen, scenario, v.dark, v.largeText)
            applyVariant(v)
            val reached = runCatching { open() }.getOrDefault(false)
            if (!reached) {
                // Only the pairs in expectedAbsent may be missing; any other unreachable screen
                // fails, with a golden or without one (which would otherwise never be recorded).
                if (goldenExists(name)) problems += "$name: screen not reachable, but it has a golden"
                else if ("$screen.$scenario" !in expectedAbsent) problems += "$name: screen not reachable and no golden (if this scenario really lacks it, add it to expectedAbsent)"
                continue
            }
            val (image, chrome, volatile) = settledScreenshot()
            if (recording) {
                savePng("record/$deviceKey/$name.png", image)?.let { problems += "$name: $it" }
                continue
            }
            val golden = loadGolden(name)
            if (golden == null) {
                savePng("out/$name.actual.png", image)?.let { problems += "$name: $it" }
                problems += "$name: no golden (new screen? record it with scripts/android-update-goldens.sh)"
                continue
            }
            val o = SnapshotDiff.Options(masks = volatile, fixedMasks = chrome)
            val r = SnapshotDiff.compare(golden, image, o)
            if (!r.passes(o)) {
                problems += "$name: ${r.summary}"
                listOfNotNull(
                    savePng("out/$name.golden.png", golden),
                    savePng("out/$name.actual.png", image),
                    r.diff?.let { savePng("out/$name.diff.png", it) },
                    save("out/$name.txt") { it.writeText("$name\t${r.summary}\nmasks: $volatile\nchrome: $chrome\n") },
                ).forEach { problems += "$name: $it" }
            }
        }
        assertTrue("$screen on $deviceKey:\n" + problems.joinToString("\n") + "\nreport: $DEVICE_OUT/out (scripts/android-ui-tests.sh pulls it to android/build/snapshots)", problems.isEmpty())
    }

    private data class Shot(val image: SnapshotDiff.Image, val chrome: List<PxRect>, val volatile: List<PxRect>)

    /** A screenshot once two in a row agree (animations done, the feed's first events in), and its masks. */
    private fun settledScreenshot(): Shot {
        var last: SnapshotDiff.Image? = null
        var shot: SnapshotDiff.Image? = null
        val exact = SnapshotDiff.Options(channelTolerance = 0, maxDifferingFraction = 0.0)
        // Gboard answers a font-scale change with its own "Keyboard font size updated [OK]" bar,
        // which pushes the key bar up and stays until dismissed: the system's, not the app's, so
        // dismiss it as a person would before the shot (it showed in some goldens and not others).
        runCatching {
            androidx.test.uiautomator.UiDevice.getInstance(instrumentation)
                .findObject(androidx.test.uiautomator.By.pkg(java.util.regex.Pattern.compile("com\\.google\\.android\\.inputmethod.*")).text("OK"))
                ?.click()
        }
        for (i in 0 until 8) {
            compose.waitForIdle()
            Thread.sleep(600)
            val s = instrumentation.uiAutomation.takeScreenshot()?.toImage() ?: continue
            shot = s
            val prev = last
            if (prev != null && SnapshotDiff.compare(prev, s, exact).passes(exact)) break
            last = s
        }
        val image = shot ?: error("no screenshot (FLAG_SECURE? the launch passes DONUT_ALLOW_SCREENSHOTS)")

        // System chrome: the status and navigation bars, the IME.
        val chrome = mutableListOf<PxRect>()
        val origin = IntArray(2)
        activity!!.onActivity { a ->
            val decor: View = a.window.decorView
            decor.getLocationOnScreen(origin)
            val insets = ViewCompat.getRootWindowInsets(decor)
            val bars = insets?.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            val ime = insets?.getInsets(WindowInsetsCompat.Type.ime())
            val w = image.width; val h = image.height
            // No insets found: mask a generous status bar.
            chrome += PxRect(0, 0, w, maxOf(bars?.top ?: 0, 1) + origin[1])
            bars?.bottom?.takeIf { it > 0 }?.let { chrome += PxRect(0, h - it, w, h) }
            bars?.left?.takeIf { it > 0 }?.let { chrome += PxRect(0, 0, it, h) }
            bars?.right?.takeIf { it > 0 }?.let { chrome += PxRect(w - it, 0, w, h) }
            ime?.bottom?.takeIf { it > 0 }?.let { chrome += PxRect(0, h - it, w, h) }
        }
        // Text that depends on the clock or on the run, not on the screen's code: only the text
        // nodes themselves, never a whole row or screen.
        val volatile = compose.onAllNodes(hasText("", substring = true), useUnmergedTree = true).fetchSemanticsNodes()
            .filter { n -> n.config.getOrNull(SemanticsProperties.Text)?.any { volatileText.matches(it.text) } == true }
            .map { it.boundsInWindow }
            .filter { it.height < image.height * 0.4f && it.width > 0 && it.height > 0 }
            .map { b -> PxRect(b.left.toInt() + origin[0], b.top.toInt() + origin[1], kotlin.math.ceil(b.right).toInt() + origin[0], kotlin.math.ceil(b.bottom).toInt() + origin[1]) }
        return Shot(image, chrome, volatile)
    }

    // ---- screens

    /** Opens the host and waits for its screen to be up (live, no hc, or failed), then its first events. */
    private fun openHostSettled(): Boolean {
        if (!runCatching { waitText(hostName, 10_000) }.isSuccess) return false
        openHost()
        val up = runCatching {
            waitFor("the host screen never came up", 20_000) {
                listOf("Shell", "Needs you", "Agents").any { exists(hasText(it)) } || exists(hasText("No herdr on this host", substring = true))
            }
        }.isSuccess
        if (up) Thread.sleep(1_500) // the scenario's first events (default: t1 turns blocked at 300 ms)
        return up
    }

    private fun fromHost(cell: String, ready: () -> Boolean): Boolean {
        if (!openHostSettled()) return false
        if (!reveal(hasText(cell) and hasClickActionOrParent(), 30_000)) return false
        compose.onAllNodes(hasText(cell) and hasClickActionOrParent())[0].performClick()
        return runCatching { waitFor("$cell never came up", 20_000, ok = ready) }.isSuccess
    }

    private fun layout(name: String, ready: () -> Boolean): Boolean = fromHost("Layouts") { exists(hasTestTag("layout-picker")) } && runCatching {
        waitFor("no $name in the layout menu", 15_000) {
            if (!exists(hasText(name) and hasClickAction())) runCatching { compose.onNodeWithTag("layout-picker").performClick() }
            exists(hasText(name) and hasClickAction())
        }
        compose.onAllNodes(hasText(name) and hasClickAction())[0].performClick()
        waitFor("$name never came up", 20_000, ok = ready)
        Thread.sleep(1_500)
    }.isSuccess

    @Test fun testSnapshotHosts() = snapshot("hosts") { runCatching { waitText(hostName, 10_000) }.isSuccess }

    @Test fun testSnapshotDashboard() = snapshot("dashboard") { openHostSettled() }

    @Test fun testSnapshotTerminal() = snapshot("terminal") {
        fromHost("Shell") {
            val t = terminalText() ?: ""
            // hostile's resize hook floods the screen with R: whole rows of it, however many
            // columns the font scale leaves (at 2.0 a row is shorter than 40).
            t.contains("donut mosh ok") || t.lines().any { l -> l.trimEnd().length >= 10 && l.trimEnd().all { it == 'R' } }
        } && run {
            settleTerminal()
            // The cursor is drawn brighter while the terminal has focus: focused in every shot
            // (hostile's resize flood left it unfocused in some runs and not others).
            activity!!.onActivity { a -> findTerminal(a.window.decorView)?.requestFocus() }
            waitFor("the terminal never took focus", 10_000) {
                var f = false; activity!!.onActivity { a -> f = findTerminal(a.window.decorView)?.isFocused == true }; f
            }
            true
        }
    }

    @Test fun testSnapshotFiles() = snapshot("files") {
        fromHost("Files") { exists(hasTestTag("files.screen")) } && run { Thread.sleep(1_500); true }
    }

    @Test fun testSnapshotCompany() = snapshot("company") {
        fromHost("Company") { !exists(hasText("Loading org…")) }
    }

    @Test fun testSnapshotSpend() = snapshot("spend") {
        fromHost("Spend") { !exists(hasText("Loading spend…")) }
    }

    @Test fun testSnapshotForwards() = snapshot("forwards") {
        fromHost("Port forwards") { exists(hasTestTag("forward.port")) }
    }

    @Test fun testSnapshotFleet() = snapshot("fleet") {
        runCatching {
            tapTag("open-fleet", 10_000)
            waitTag("fleet-needs-you-count", 20_000)
            Thread.sleep(2_000)
        }.isSuccess
    }

    @Test fun testSnapshotKanban() = snapshot("kanban") { layout("Kanban") { exists(hasTestTag("layout-board")) } }

    // Every card's screen read ("…" is a card still loading: a golden once caught one mid-read).
    @Test fun testSnapshotWall() = snapshot("wall") {
        layout("Wall") { exists(hasTestTag("wall")) && compose.onAllNodes(hasText("…"), useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }
    }
}
