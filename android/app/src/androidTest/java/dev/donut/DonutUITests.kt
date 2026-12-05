package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.net.HttpURLConnection
import java.net.URL

/**
 * The default scenario's core flows (ios/DonutUITests/DonutUITests.swift): the dashboard, a mosh
 * shell, compose, files, the company view, chat, tabs and a port forward.
 */
@RunWith(AndroidJUnit4::class)
class DonutUITests : DonutTest() {
    @Test fun testDashboardShowsNeedsYou() {
        openHost()
        val t0 = System.currentTimeMillis(); waitText("Needs you", 40_000); android.util.Log.i("DONUTTEST", "live after ${System.currentTimeMillis() - t0} ms")
        waitText("acme-eng-lead", 10_000)
        assertTrue("rory isn't listed", reveal(hasText("rory")))
    }

    @Test fun testShellOverMoshTypesAndEchoes() {
        openShell()
        // Not the SSH fallback: that would say so in a notice.
        assertTrue("fell back to SSH", !exists(hasText("mosh unavailable", substring = true)))
        typeInTerminal("hello\n")
        waitTerminal("hello")
    }

    @Test fun testComposeSendsText() {
        openShell()
        tapTag("keybar.compose")
        waitTag("compose.text", 5_000)
        compose.onNodeWithTag("compose.text").performTextInput("from compose")
        compose.onNodeWithTag("compose.send").performClick()
        // The shell is `stty -echo; cat`: the text shows only once cat gets the line, so this also
        // proves Send pressed Enter.
        waitTerminal("from compose")
    }

    @Test fun testComposeInsertDoesNotRunTheLine() {
        openShell()
        tapTag("keybar.compose")
        waitTag("compose.text", 5_000)
        compose.onNodeWithTag("compose.text").performTextInput("inserted only")
        compose.onNodeWithTag("compose.insert").performClick()
        waitGone(hasTestTag("compose.text"), "the compose sheet didn't close")
        // The text is typed into the line but not entered: what is typed next joins the same
        // line. Had Insert pressed Enter, `cat` would print "inserted only" and "-tail" apart.
        typeInTerminal("-tail\n")
        waitFor("the inserted text never reached the shell") { (terminalText() ?: "").contains("-tail") }
        val t = terminalText() ?: ""
        assertTrue("Insert ran the line (\"inserted only\" and \"-tail\" on separate lines): $t", t.contains("inserted only-tail"))
    }

    @Test fun testFilesEditAndSave() {
        openHost()
        tapCell("Files")
        tapCell("notes.txt")
        waitTag("editor", 10_000)
        val stamp = "ui-${System.currentTimeMillis() / 1000}"
        compose.onNodeWithTag("editor").performTextInput(stamp)
        compose.onNodeWithTag("editor.save").assertIsEnabled().performClick()
        // Saved when Save goes disabled again (text == what was written).
        waitFor("Save never went disabled (not saved)", 10_000) {
            compose.onNodeWithTag("editor.save").fetchSemanticsNode().config.contains(androidx.compose.ui.semantics.SemanticsProperties.Disabled)
        }
        back()
        tapCell("notes.txt")
        waitTag("editor", 10_000)
        waitFor("the reopened file doesn't have the edit", 10_000) { textsOf(hasTestTag("editor")).any { stamp in it } }
    }

    @Test fun testCompanyView() {
        openHost()
        tapCell("Company")
        waitText("Acme Robotics")
        tapCell("acme-web")
        waitText("Wim One", 10_000)
    }

    @Test fun testChatBubbles() {
        openHost()
        // Long-press a row to peek; an agent with a transcript opens on its chat.
        peek("acme-eng-lead")
        waitFor("the peek sheet has no Chat chip", 5_000) { exists(hasText("Chat") and hasAnyAncestor(hasTestTag("peek.sheet"))) }
        waitText("Can you make the login page load faster?")
    }

    @Test fun testTabsKeepTwoSessions() {
        openHost()
        tapCell("acme-eng-lead")
        waitTerminal("donut mosh ok")
        back()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        waitFor("not two session chips: ${textsOf(hasTestTag("session-chip"))}", 10_000) {
            compose.onAllNodes(hasTestTag("session-chip")).fetchSemanticsNodes().size == 2
        }
        val chips = textsOf(hasTestTag("session-chip"))
        assertTrue("every chip names its host: $chips", chips.all { hostName in it })
    }

    @Test fun testPortForward() {
        openHost()
        tapCell("Port forwards")
        waitTag("forward.port", 10_000)
        compose.onNodeWithTag("forward.port").performTextInput("$httpPort")
        tapCell("Forward")
        waitFor("no forward row", 15_000) { exists(hasText("localhost:", substring = true)) }
        val local = textsOf(hasText("localhost:", substring = true)).firstNotNullOf { Regex("localhost:(\\d+)").find(it) }.groupValues[1]
        // The tunnel really carries traffic: the page from this Mac's web server, through the phone's port.
        val c = URL("http://127.0.0.1:$local/").openConnection() as HttpURLConnection
        c.connectTimeout = 5_000; c.readTimeout = 10_000
        val body = c.inputStream.bufferedReader().readText()
        assertEquals(200, c.responseCode)
        assertTrue(body, body.contains("donut tunnel ok"))
    }
}
