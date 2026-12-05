package dev.donut

import android.graphics.Bitmap
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckPreset
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckResult.AccessibilityCheckResultType
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityHierarchyCheckResult
import com.google.android.apps.common.testing.accessibility.framework.Parameters
import com.google.android.apps.common.testing.accessibility.framework.checks.TextContrastCheck
import com.google.android.apps.common.testing.accessibility.framework.checks.TextSizeCheck
import com.google.android.apps.common.testing.accessibility.framework.uielement.AccessibilityHierarchyAndroid
import com.google.android.apps.common.testing.accessibility.framework.utils.contrast.BitmapImage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.util.Locale

/**
 * Accessibility (#23 #29), the twin of ios/DonutUITests/AccessibilityUITests.swift: Google's
 * Accessibility Test Framework (the checks Espresso's AccessibilityChecks and Compose's
 * enableAccessibilityChecks run) over the main screens as an accessibility service sees them,
 * what TalkBack hears on the key bar and the dashboard, and the largest font scale.
 *
 * The audit reads the active window's AccessibilityNodeInfo tree (Compose's semantics as
 * TalkBack gets them), with a screenshot for the contrast checks, and fails on every ERROR, as
 * Espresso's AccessibilityChecks does by default. The one exception, as on iOS: the terminal grid
 * draws text it doesn't own (the host's colours, pinch zoom), so its text contrast and size are
 * the remote's, not the app's.
 */
@RunWith(AndroidJUnit4::class)
class AccessibilityUITests : DonutTest() {
    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private val checks by lazy { AccessibilityCheckPreset.getAccessibilityHierarchyChecksForPreset(AccessibilityCheckPreset.LATEST) }

    private fun relaunchForAudit() = launch(seed(arg("donutPort")!!.toInt(), arg("donutPin")), mapOf(TestHooks.ALLOW_SCREENSHOTS to "1"))

    /** The terminal grid's own text: the host's colours and size (see the class comment). */
    private fun ignored(r: AccessibilityHierarchyCheckResult): Boolean {
        val cls = r.element?.className?.toString() ?: ""
        return cls.endsWith("TerminalGridView") && (r.sourceCheckClass == TextContrastCheck::class.java || r.sourceCheckClass == TextSizeCheck::class.java)
    }

    private fun describe(r: AccessibilityHierarchyCheckResult): String {
        val e = r.element
        val what = listOfNotNull(e?.className, e?.text?.toString()?.take(60), e?.contentDescription?.toString()?.take(60), e?.boundsInScreen?.toString())
            .joinToString(" ")
        return "${r.sourceCheckClass.simpleName}: ${r.getMessage(Locale.ENGLISH)} [$what]"
    }

    /** Wait until two screenshots in a row agree (lists and sheets have stopped moving). */
    private fun waitUntilStill() {
        var last: Bitmap? = null
        for (i in 0 until 10) {
            compose.waitForIdle()
            Thread.sleep(400)
            val now = instrumentation.uiAutomation.takeScreenshot() ?: continue
            if (last != null && last.sameAs(now)) return
            last = now
        }
    }

    /** Scroll the screen's lists back to the top, as a person arriving would see it. */
    private fun scrollToTop() {
        for (i in compose.onAllNodes(hasScrollToIndexAction()).fetchSemanticsNodes().indices) {
            runCatching { compose.onAllNodes(hasScrollToIndexAction())[i].performScrollToIndex(0) }
        }
    }

    /** Every ATF check over the active window; fails on each ERROR that isn't [ignored]. */
    private fun audit(screen: String) {
        scrollToTop()
        waitUntilStill()
        val ui = instrumentation.uiAutomation
        var root = ui.rootInActiveWindow
        for (i in 0 until 10) { if (root != null) break; Thread.sleep(300); root = ui.rootInActiveWindow }
        if (root == null) fail("$screen: no accessibility tree for the active window")
        val hierarchy = AccessibilityHierarchyAndroid.newBuilder(root!!, instrumentation.targetContext).build()
        val params = Parameters()
        val shot = ui.takeScreenshot()
        if (shot == null) fail("$screen: no screenshot for the contrast checks (FLAG_SECURE?)")
        params.putScreenCapture(BitmapImage(shot!!.copy(Bitmap.Config.ARGB_8888, false)))
        val results = checks.flatMap { it.runCheckOnHierarchy(hierarchy, null, params) }
        val errors = results.filter { it.type == AccessibilityCheckResultType.ERROR && !ignored(it) }
        // The audit really looked at this screen: it saw more than a window frame.
        assertTrue("$screen: the audit saw ${hierarchy.activeWindow.allViews.size} elements", hierarchy.activeWindow.allViews.size > 3)
        assertTrue("$screen: ${errors.size} accessibility error(s):\n" + errors.joinToString("\n") { describe(it) }, errors.isEmpty())
    }

    // ---- the audit

    /** Hosts, a host's dashboard, the terminal with its key bar, Files, Company, Spend. */
    @Test fun testAccessibilityAudit() {
        relaunchForAudit()
        waitText(hostName, 10_000)
        audit("hosts")
        openHost()
        assertHubLive()
        audit("dashboard")
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        settleTerminal()
        audit("terminal")
        back()
        tapCell("Files")
        waitTag("files.screen", 15_000)
        waitFor("Files never listed the sandbox", 15_000) { exists(hasText("notes.txt", substring = true)) || exists(hasText("bytes", substring = true)) }
        audit("files")
        pressBack()
        assertHubLive()
        tapCell("Company")
        waitFor("Company is still loading", 15_000) { !exists(hasText("Loading org…")) }
        audit("company")
        back()
        tapCell("Spend")
        waitFor("Spend is still loading", 15_000) { !exists(hasText("Loading spend…")) }
        audit("spend")
    }

    // ---- what TalkBack hears

    private fun desc(tag: String): String =
        compose.onNodeWithTag(tag).fetchSemanticsNode().config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString(" ") ?: ""

    private fun state(tag: String): String? = compose.onNodeWithTag(tag).fetchSemanticsNode().config.getOrNull(SemanticsProperties.StateDescription)

    private fun selected(tag: String): Boolean = compose.onNodeWithTag(tag).fetchSemanticsNode().config.getOrNull(SemanticsProperties.Selected) == true

    /** Keys say words, not glyphs; sticky modifiers say Off / Next key / Locked. */
    @Test fun testTalkBackKeyBar() {
        openShell()
        val glyphs = listOf("esc", "tab", "↑", "↓", "←", "→", "^C", "|", "~", "/", "-", "_", "`", "{", "}", "[", "]", "<", ">", "$", "&", "paste")
        for (g in glyphs) {
            assertTrue("no key.$g", exists(hasTestTag("key.$g")))
            val said = desc("key.$g")
            assertNotEquals("key $g is read out as its glyph", g, said)
            assertTrue("key $g says \"$said\"", said.length > 2 && said.all { it.isLetter() || it == ' ' })
            assertFalse("key $g also reads its glyph: ${textsOf(hasTestTag("key.$g"))}",
                compose.onNodeWithTag("key.$g").fetchSemanticsNode().config.getOrNull(SemanticsProperties.Text)?.any { it.text == g } == true)
        }
        assertEquals("Compose or dictate", desc("keybar.compose"))

        assertTrue("the Ctrl modifier isn't reachable", exists(hasTestTag("key.ctrl")))
        assertEquals("Control", desc("key.ctrl"))
        assertEquals("Off", state("key.ctrl"))
        assertFalse(selected("key.ctrl"))
        compose.onNodeWithTag("key.ctrl").performClick()
        waitFor("Ctrl armed for the next key", 3_000) { state("key.ctrl") == "Next key" && selected("key.ctrl") }
        compose.onNodeWithTag("key.ctrl").performClick()
        waitFor("Ctrl locked", 3_000) { state("key.ctrl") == "Locked" && selected("key.ctrl") }
        compose.onNodeWithTag("key.ctrl").performClick()
        waitFor("Ctrl off again", 3_000) { state("key.ctrl") == "Off" && !selected("key.ctrl") }
        assertEquals("Alt", desc("key.alt"))
        assertEquals("Off", state("key.alt"))
    }

    /**
     * On the dashboard an agent row is one element that says who it is and that it's blocked
     * (the state dot is colour only), and a one-tap answer says what it sends.
     */
    @Test fun testTalkBackDashboard() {
        openHost()
        waitText("Needs you", 15_000)
        waitFor("acme-eng-lead isn't one element saying it's blocked: \"${rowText("acme-eng-lead")}\"", 15_000) {
            "blocked" in rowText("acme-eng-lead")
        }
        assertTrue(reveal(hasTestTag("answer-t1-2"), 15_000))
        assertTrue("answer says ${textsOf(hasTestTag("answer-t1-2"))}", textsOf(hasTestTag("answer-t1-2")).any { "SQLite" in it })
    }

    // ---- the largest font scale

    /**
     * Font scale 2.0 (the largest the settings offer; iOS: AccessibilityXXXL): the audit passes on
     * the hosts, the dashboard and the terminal, and the whole flow still works (host, Needs you,
     * a one-tap answer, the shell, compose).
     */
    @Test fun testLargestFontScale() {
        val before = deviceShell("settings get system font_scale").trim().takeIf { it.toFloatOrNull() != null } ?: "1.0"
        try {
            deviceShell("settings put system font_scale 2.0")
            relaunchForAudit()
            waitFor("the font scale didn't apply", 10_000) {
                var s = 0f
                activity!!.onActivity { s = it.resources.configuration.fontScale }
                s >= 1.99f
            }
            waitText(hostName, 10_000)
            audit("hosts at 2.0")
            openHost()
            assertHubLive()
            audit("dashboard at 2.0")
            assertTrue("no one-tap answer at 2.0", reveal(hasTestTag("answer-t1-2"), 15_000))
            tapCell("Shell")
            waitTerminal("donut mosh ok")
            settleTerminal()
            audit("terminal at 2.0")
            tapTag("keybar.compose")
            waitTag("compose.text", 10_000)
            compose.onNodeWithTag("compose.text").performTextInput("big text")
            tapTag("compose.send")
            waitTerminal("big text", 20_000)
        } finally {
            deviceShell("settings put system font_scale $before")
        }
    }
}
