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
import java.net.HttpURLConnection
import java.net.URL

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

    /** Where every node with [text] is, and the panes, for a failure message. */
    private fun where(text: String): String =
        (compose.onAllNodes(hasText(text)).fetchSemanticsNodes() + compose.onAllNodes(hasText(text), useUnmergedTree = true).fetchSemanticsNodes())
            .joinToString { it.boundsInWindow.toString() } + " list=${bounds("pane.list")} detail=${bounds("pane.detail")}"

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
        waitFor("the hub isn't in the detail pane", 10_000, { ": ${where("Needs you")}" }) { reveal(hasText("Needs you"), 5_000) && inPane("Needs you", "pane.detail") }
        waitFor("the hosts list went away when the host opened", 5_000) { inPane(hostName, "pane.list") }
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        settleTerminal()
        val t = terminalRect()!!
        val list = bounds("pane.list")
        assertTrue("terminal $t overlaps the list $list", t.left >= list.right - 1)
        assertTrue("terminal squeezed: $t of ${bounds("pane.detail")}", t.width > bounds("pane.detail").width * 0.9f)
        // The agents beside the terminal.
        // (Scrolled to: tapping Shell left the host's list scrolled down past its first agents.)
        waitFor("no agents beside the terminal", 30_000) { reveal(hasText("acme-eng-lead"), 5_000) && inPane("acme-eng-lead", "pane.list") }
        typeInTerminal("wide-shell\n")
        waitTerminal("wide-shell")
        tapCell("acme-eng-lead")
        waitChips(2, "the agent beside the shell didn't open a second session")
        waitFor("the agent's terminal didn't replace the shell's", 20_000) {
            terminalText()?.let { "donut mosh ok" in it && "wide-shell" !in it } == true
        }
        assertTrue("the agents left the list pane", reveal(hasText("acme-eng-lead"), 5_000) && inPane("acme-eng-lead", "pane.list"))
    }

    /**
     * Fold and unfold (the display changes shape under the app): the same activity and the same
     * session throughout, its screen and its keyboard input intact, one pane or two to fit.
     */
    @Test fun testFoldAndUnfoldKeepTheSession() {
        fold()
        openShell()
        settleTerminal()
        val before = activityId()
        typeInTerminal("folded-${before % 1000}\n")
        waitTerminal("folded-${before % 1000}")
        unfold()
        waitTerminal("folded-${before % 1000}")
        settleTerminal()
        assertEquals("unfolding recreated the activity", before, activityId())
        waitChips(1, "unfolding changed the sessions")
        assertTrue("the open host's screen isn't beside the terminal", reveal(hasText("Shell"), 15_000) && inPane("Shell", "pane.list"))
        typeInTerminal("unfolded\n")
        waitTerminal("unfolded")
        fold()
        waitTerminal("unfolded")
        settleTerminal()
        assertEquals("folding recreated the activity", before, activityId())
        waitChips(1, "folding changed the sessions")
        typeInTerminal("refolded\n")
        waitTerminal("refolded")
    }

    /**
     * Ctrl+Shift+T opens a shell (from the hosts list: on the only host) and then a second one;
     * Ctrl+Shift+1 / 2, Ctrl+Tab and Ctrl+Shift+[ switch; plain Ctrl+W is the terminal's; Ctrl+Shift+W closes.
     */
    @Test fun testKeyboardShortcutsOpenSwitchAndCloseSessions() {
        waitText(hostName, 10_000)
        chord(KeyEvent.KEYCODE_T, ctrlShift)
        waitTerminal("donut mosh ok")
        waitChips(1, "Ctrl+Shift+T from the hosts list opened no shell")
        settleTerminal()
        typeInTerminal("first-tab\n")
        waitTerminal("first-tab")

        chord(KeyEvent.KEYCODE_T, ctrlShift)
        waitChips(2, "Ctrl+Shift+T opened no second shell")
        waitFor("Ctrl+Shift+T showed the first shell, not a new one", 20_000) {
            terminalText()?.let { "donut mosh ok" in it && "first-tab" !in it } == true
        }

        // Ctrl+Shift, not Meta: Android 16+ takes Meta+digit for itself before any app sees it
        // (the key never reaches the activity). Shortcut.match still maps Meta for a keyboard
        // whose system lets it through.
        chord(KeyEvent.KEYCODE_1, ctrlShift)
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

    /** The window's sessions, open or not on screen (the model, not what the chips show). */
    private fun sessionCount(): Int {
        var n = -1
        activity!!.onActivity { n = androidx.lifecycle.ViewModelProvider(it)[DonutModel::class.java].sessions.sessions.size }
        return n
    }

    /** The phone's end of a forward to this Mac's web server carries its page. */
    private fun assertTunnel(local: String, what: String) {
        val body = runCatching {
            val c = URL("http://127.0.0.1:$local/").openConnection() as HttpURLConnection
            c.connectTimeout = 5_000; c.readTimeout = 10_000
            c.inputStream.bufferedReader().use { it.readText() }
        }.getOrElse { "$it" }
        assertTrue("$what: $body", body.contains("donut tunnel ok"))
    }

    /**
     * An open Port forwards, its forward live, survives fold and unfold (the screen moves between
     * one pane and two and keeps its state, SSH and forwards) and a terminal opening beside it
     * (the host's screen moves from the detail pane to the list pane).
     */
    @Test fun testFoldAndUnfoldKeepPortForwards() {
        unfold()
        openHost()
        tapCell("Port forwards")
        waitTag("forward.port", 10_000)
        compose.onNodeWithTag("forward.port").performTextInput("$httpPort")
        tapCell("Forward")
        waitFor("no forward row", 15_000) { exists(hasText("localhost:", substring = true)) }
        val row = textsOf(hasText("localhost:", substring = true)).first()
        val local = Regex("localhost:(\\d+)").find(row)!!.groupValues[1]
        assertTunnel(local, "the forward doesn't carry traffic")

        fold()
        waitTag("forward.port", 5_000)
        assertTrue("folding lost the forward: ${screen()}", exists(hasText("localhost:$local", substring = true)))
        assertTunnel(local, "folding stopped the forward")

        unfold()
        waitTag("forward.port", 5_000)
        assertTrue("unfolding lost the forward: ${screen()}", exists(hasText("localhost:$local", substring = true)))
        assertTrue("Port forwards isn't in the detail pane", inPane("localhost:$local", "pane.detail"))
        assertTunnel(local, "unfolding stopped the forward")

        // A shell opens beside it: the host's screen, Port forwards and all, moves to the list pane.
        chord(KeyEvent.KEYCODE_T, ctrlShift)
        waitTerminal("donut mosh ok")
        waitFor("Port forwards didn't move beside the terminal: ${screen()}", 10_000) { inPane("localhost:$local", "pane.list") }
        assertTunnel(local, "opening a terminal stopped the forward")
    }

    /**
     * Two panes, a terminal up, Files opened from the host beside it: the files cover the
     * terminal, so Ctrl+Shift+W must not close the session nobody can see, and Ctrl+Shift+1 brings
     * that session back over the files.
     */
    @Test fun testShortcutsLeaveASessionHiddenByFilesAlone() {
        unfold()
        openShell()
        settleTerminal()
        typeInTerminal("hidden-shell\n")
        waitTerminal("hidden-shell")
        waitChips(1, "not one session")
        waitFor("the host isn't beside the terminal", 10_000) { reveal(hasText("Files"), 5_000) && inPane("Files", "pane.list") }
        tapCell("Files")
        waitFor("Files didn't replace the terminal", 15_000) { terminalRect() == null }

        chord(KeyEvent.KEYCODE_W, ctrlShift)
        assertEquals("Ctrl+Shift+W closed the session hidden under Files", 1, sessionCount())
        chord(KeyEvent.KEYCODE_TAB, ctrl)
        assertEquals("Ctrl+Tab changed the sessions", 1, sessionCount())

        chord(KeyEvent.KEYCODE_1, ctrlShift)
        waitTerminal("hidden-shell", 10_000)
        waitChips(1, "the session isn't back")
        // On screen again, Ctrl+Shift+W is the session's to close.
        chord(KeyEvent.KEYCODE_W, ctrlShift)
        assertEquals("Ctrl+Shift+W didn't close the session on screen", 0, sessionCount())
    }

    /** Type into whatever has focus, as a hardware keyboard: nothing focused, nothing typed. */
    private fun keys(text: String) { instrumentation.sendStringSync(text); compose.waitForIdle() }

    /**
     * Ctrl+Shift+K opens the palette with its field focused (typed keys, not a test's text input,
     * which focuses the field itself); typing ranks it (the core's paletteRank), Enter opens the top one.
     */
    @Test fun testCommandPaletteRanksAndOpens() {
        waitText(hostName, 10_000)
        chord(KeyEvent.KEYCODE_K, ctrlShift)
        waitTag("palette.query", 10_000)
        keys("files")
        waitFor("\"files\" didn't rank Files first (the field took no keys?): ${textsOf(hasTestTag("palette.query"))}", 5_000) {
            textsOf(hasTestTag("palette.item.0")).firstOrNull()?.trim()?.startsWith("Files on $hostName") == true
        }
        // A scattered match: "New shell on testsshd (dev)".
        repeat("files".length) { chord(KeyEvent.KEYCODE_DEL) }
        keys("nwshl")
        waitFor("\"nwshl\" didn't rank New shell first", 5_000) {
            textsOf(hasTestTag("palette.item.0")).firstOrNull()?.trim()?.startsWith("New shell on $hostName") == true
        }
        chord(KeyEvent.KEYCODE_ENTER)
        waitGone(hasTestTag("palette.query"), "Enter didn't pick from the palette")
        waitTerminal("donut mosh ok", 20_000)
        waitChips(1, "the palette's New shell opened more than one session")

        // Ctrl+Shift+K again (Meta chords are the system's on Android 16+) brings it back with
        // the open session first-class; Escape closes it.
        chord(KeyEvent.KEYCODE_K, ctrlShift)
        waitTag("palette.query", 10_000)
        keys("switch")
        waitFor("the open session isn't in the palette", 5_000) {
            textsOf(hasTestTag("palette.item.0")).firstOrNull()?.trim()?.startsWith("Switch to") == true
        }
        chord(KeyEvent.KEYCODE_ESCAPE)
        waitGone(hasTestTag("palette.query"), "Escape didn't close the palette")
        waitChips(1, "closing the palette changed the sessions")
    }
}
