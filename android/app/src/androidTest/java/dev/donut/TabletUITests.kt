package dev.donut

import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.test.*
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Tablets and foldables (#33), the Android twin of ios/DonutUITests/IPadUITests.swift: two panes at
 * medium width and up, the hardware-keyboard commands, the command palette, and a fold / unfold
 * that keeps the session. The display is resized with `wm size` (a tablet's or an unfolded
 * foldable's shape on any emulator) and put back after every test.
 */
class TabletUITests : DonutTest() {
    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private var resized = false

    private fun sh(cmd: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(instrumentation.uiAutomation.executeShellCommand(cmd)).bufferedReader().use { it.readText() }

    /** The display's density now (an override wins over the physical one). */
    private fun density(): Int =
        Regex("density: (\\d+)").findAll(sh("wm density")).lastOrNull()?.groupValues?.get(1)?.toInt() ?: 420

    /** Make the display [w]x[h] dp: `wm size` takes pixels. */
    private fun displayDp(w: Int, h: Int) {
        val d = density()
        sh("wm size ${w * d / 160}x${h * d / 160}")
        resized = true
    }

    /** An unfolded foldable / a small tablet in landscape: two panes. */
    private fun unfold() {
        displayDp(900, 760)
        waitTag("pane.list")
    }

    /** A phone's shape: one pane. */
    private fun fold() {
        displayDp(400, 860)
        waitGone(hasTestTag("pane.list"), "still two panes on a phone-shaped display")
    }

    @After fun resetDisplay() { if (resized) sh("wm size reset"); resized = false }

    private val ctrlShift = KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON or KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON
    private val ctrl = KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON
    private val metaKey = KeyEvent.META_META_ON or KeyEvent.META_META_LEFT_ON

    /** Press and release [keyCode] with [meta] held, as a hardware keyboard would. */
    private fun chord(keyCode: Int, meta: Int = 0) {
        val now = SystemClock.uptimeMillis()
        instrumentation.sendKeySync(KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0, meta))
        instrumentation.sendKeySync(KeyEvent(now, now, KeyEvent.ACTION_UP, keyCode, 0, meta))
        compose.waitForIdle()
    }

    private fun chips() = compose.onAllNodes(hasTestTag("session-chip")).fetchSemanticsNodes().size

    private fun waitChips(n: Int, what: String) =
        waitFor("$what: ${textsOf(hasTestTag("session-chip"))}", 15_000) { chips() == n }

    private fun bounds(tag: String): Rect = compose.onAllNodes(hasTestTag(tag))[0].fetchSemanticsNode().boundsInWindow

    /** Where the shown terminal view is in the window, in pixels. */
    private fun terminalRect(): Rect? {
        var out: Rect? = null
        fun walk(v: View) {
            if (out != null) return
            if (v is TerminalGridView && v.isShown) {
                val at = IntArray(2).also { v.getLocationInWindow(it) }
                out = Rect(at[0].toFloat(), at[1].toFloat(), (at[0] + v.width).toFloat(), (at[1] + v.height).toFloat())
            }
            if (v is ViewGroup) for (i in 0 until v.childCount) walk(v.getChildAt(i))
        }
        activity!!.onActivity { walk(it.window.decorView) }
        return out
    }

    private fun activityId(): Int { var id = 0; activity!!.onActivity { id = System.identityHashCode(it) }; return id }

    /** Some node with [text] lies inside the pane tagged [pane]. */
    private fun inPane(text: String, pane: String): Boolean {
        val p = bounds(pane)
        return (compose.onAllNodes(hasText(text)).fetchSemanticsNodes() + compose.onAllNodes(hasText(text), useUnmergedTree = true).fetchSemanticsNodes())
            .any { n -> n.boundsInWindow.let { it.left >= p.left - 1 && it.right <= p.right + 1 && it.width > 0 } }
    }

    /**
     * Wide: the hosts sit beside the open host's screen, and once a shell is up the host's agents
     * sit beside the terminal; tapping one there opens it in the terminal's place.
     */
    @Test fun testTwoPanesKeepHostsBesideHostAndAgentsBesideTerminal() {
        unfold()
        waitTag("detail.empty")
        waitText(hostName, 10_000)
        assertTrue("the host isn't in the list pane", inPane(hostName, "pane.list"))
        assertTrue("the detail pane isn't beside the list", bounds("pane.detail").left >= bounds("pane.list").right - 1)
        openHost()
        assertHubLive()
        assertTrue("the hub isn't in the detail pane", inPane("Needs you", "pane.detail"))
        waitFor("the hosts list went away when the host opened", 5_000) { inPane(hostName, "pane.list") }
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        val t = terminalRect()!!
        val list = bounds("pane.list")
        assertTrue("terminal $t overlaps the list $list", t.left >= list.right - 1)
        assertTrue("terminal squeezed: $t of ${bounds("pane.detail")}", t.width > bounds("pane.detail").width * 0.9f)
        // The agents beside the terminal.
        waitFor("no agents beside the terminal", 30_000) { inPane("acme-eng-lead", "pane.list") }
        typeInTerminal("wide-shell\n")
        waitTerminal("wide-shell")
        tapCell("acme-eng-lead")
        waitChips(2, "the agent beside the shell didn't open a second session")
        waitFor("the agent's terminal didn't replace the shell's", 20_000) {
            terminalText()?.let { "donut mosh ok" in it && "wide-shell" !in it } == true
        }
        assertTrue("the agents left the list pane", inPane("acme-eng-lead", "pane.list"))
    }

    /**
     * Fold and unfold (the display changes shape under the app): the same activity and the same
     * session throughout, its screen and its keyboard input intact, one pane or two to fit.
     */
    @Test fun testFoldAndUnfoldKeepTheSession() {
        fold()
        openShell()
        val before = activityId()
        typeInTerminal("folded-${before % 1000}\n")
        waitTerminal("folded-${before % 1000}")
        unfold()
        waitTerminal("folded-${before % 1000}")
        assertEquals("unfolding recreated the activity", before, activityId())
        waitChips(1, "unfolding changed the sessions")
        assertTrue("the open host's screen isn't beside the terminal", reveal(hasText("Shell"), 15_000) && inPane("Shell", "pane.list"))
        typeInTerminal("unfolded\n")
        waitTerminal("unfolded")
        fold()
        waitTerminal("unfolded")
        assertEquals("folding recreated the activity", before, activityId())
        waitChips(1, "folding changed the sessions")
        typeInTerminal("refolded\n")
        waitTerminal("refolded")
    }

    /**
     * Ctrl+Shift+T opens a shell (from the hosts list: on the only host) and then a second one;
     * Meta+1 / Ctrl+Shift+2, Ctrl+Tab and Ctrl+Shift+[ switch; plain Ctrl+W is the terminal's; Ctrl+Shift+W closes.
     */
    @Test fun testKeyboardShortcutsOpenSwitchAndCloseSessions() {
        waitText(hostName, 10_000)
        chord(KeyEvent.KEYCODE_T, ctrlShift)
        waitTerminal("donut mosh ok")
        waitChips(1, "Ctrl+Shift+T from the hosts list opened no shell")
        typeInTerminal("first-tab\n")
        waitTerminal("first-tab")

        chord(KeyEvent.KEYCODE_T, ctrlShift)
        waitChips(2, "Ctrl+Shift+T opened no second shell")
        waitFor("Ctrl+Shift+T showed the first shell, not a new one", 20_000) {
            terminalText()?.let { "donut mosh ok" in it && "first-tab" !in it } == true
        }

        chord(KeyEvent.KEYCODE_1, metaKey)
        waitTerminal("first-tab", 10_000)
        chord(KeyEvent.KEYCODE_2, ctrlShift)
        waitFor("Ctrl+Shift+2 didn't switch to the second shell", 10_000) { terminalText()?.contains("first-tab") == false }
        chord(KeyEvent.KEYCODE_TAB, ctrl)
        waitTerminal("first-tab", 10_000) // wraps to the first
        chord(KeyEvent.KEYCODE_LEFT_BRACKET, ctrlShift)
        waitFor("Ctrl+Shift+[ didn't go back to the second shell", 10_000) { terminalText()?.contains("first-tab") == false }

        // Plain Ctrl+W belongs to the shell (delete a word): the app must not take it.
        chord(KeyEvent.KEYCODE_W, ctrl)
        typeInTerminal("still-two\n")
        waitTerminal("still-two")
        assertEquals("plain Ctrl+W closed a session: ${textsOf(hasTestTag("session-chip"))}", 2, chips())

        chord(KeyEvent.KEYCODE_W, ctrlShift)
        waitChips(1, "Ctrl+Shift+W didn't close the shell")
        waitTerminal("first-tab", 10_000)
    }

    /** Ctrl+Shift+K opens the palette; typing ranks it (the core's paletteRank), Enter opens the top one. */
    @Test fun testCommandPaletteRanksAndOpens() {
        waitText(hostName, 10_000)
        chord(KeyEvent.KEYCODE_K, ctrlShift)
        waitTag("palette.query", 10_000)
        compose.onNodeWithTag("palette.query").performTextInput("files")
        waitFor("\"files\" didn't rank Files first", 5_000) {
            textsOf(hasTestTag("palette.item.0")).firstOrNull()?.trim()?.startsWith("Files on $hostName") == true
        }
        // A scattered match: "New shell on testsshd (dev)".
        compose.onNodeWithTag("palette.query").performTextReplacement("nwshl")
        waitFor("\"nwshl\" didn't rank New shell first", 5_000) {
            textsOf(hasTestTag("palette.item.0")).firstOrNull()?.trim()?.startsWith("New shell on $hostName") == true
        }
        chord(KeyEvent.KEYCODE_ENTER)
        waitGone(hasTestTag("palette.query"), "Enter didn't pick from the palette")
        waitTerminal("donut mosh ok", 20_000)
        waitChips(1, "the palette's New shell opened more than one session")

        // Meta+K brings it back with the open session first-class; Escape closes it.
        chord(KeyEvent.KEYCODE_K, metaKey)
        waitTag("palette.query", 10_000)
        compose.onNodeWithTag("palette.query").performTextInput("switch")
        waitFor("the open session isn't in the palette", 5_000) {
            textsOf(hasTestTag("palette.item.0")).firstOrNull()?.trim()?.startsWith("Switch to") == true
        }
        chord(KeyEvent.KEYCODE_ESCAPE)
        waitGone(hasTestTag("palette.query"), "Escape didn't close the palette")
        waitChips(1, "closing the palette changed the sessions")
    }
}
