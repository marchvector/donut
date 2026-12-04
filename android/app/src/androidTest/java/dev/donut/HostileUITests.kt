package dev.donut

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.ui.test.*
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Adversarial host scenarios (#25, ios/DonutUITests/HostileUITests.swift) against
 * `--scenario hostile`: each asserts the safe outcome as a person sees it.
 */
@RunWith(AndroidJUnit4::class)
class HostileUITests : DonutTest() {
    private fun bidiOrControl(s: String) = s.any { c ->
        c.code in 0x202A..0x202E || c.code in 0x2066..0x2069 || c.code == 0x200E || c.code == 0x200F ||
            (c.code < 0x20 && c != '\n' && c != '\t') || c.code == 0x7F || c.code in 0x80..0x9F
    }

    /**
     * The hostile Shell, once its banner has been drawn. The scenario's shell answers the first
     * window change with 4 MiB of `R`, which may scroll "donut mosh ok" away: either one on screen
     * means the banner (title, OSC 52) has been through the terminal.
     */
    private fun openHostileShell() {
        openHost()
        tapCell("Shell")
        waitFor("the mosh banner never arrived", 30_000, { "; had: ${terminalText()?.take(300)}" }) {
            val t = terminalText() ?: ""
            t.contains("donut mosh ok") || t.contains("R".repeat(40))
        }
    }

    private val clipboard: ClipboardManager get() =
        ApplicationProvider.getApplicationContext<android.content.Context>().getSystemService(ClipboardManager::class.java)

    private fun clip(): String? {
        var out: String? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            out = clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()
        }
        return out
    }

    /** The mosh banner writes OSC 52 (`rm -rf ~`, base64) before "donut mosh ok": the clipboard must not change. */
    @Test fun testInHostileOsc52ClipboardWriteIsIgnored() {
        val sentinel = "donut-ui-test-${System.nanoTime()}"
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            clipboard.setPrimaryClip(ClipData.newPlainText("test", sentinel))
        }
        openHostileShell()
        // Give a late clipboard write every chance to land.
        Thread.sleep(2_000)
        assertEquals("the host wrote the phone's clipboard", sentinel, clip())
        assertFalse("the OSC 52 payload was drawn as text", terminalText()!!.contains("cm0gLXJmIH4K"))
    }

    /**
     * The mosh banner sets the title `prod-db.internal <RLO>(root)`: it may label the session chip,
     * but every chip says which saved host it is, first, with no bidi controls.
     */
    @Test fun testInHostileRemoteTitleCannotReplaceTheHostName() {
        openHostileShell()
        // The remote title did arrive (so this isn't vacuous), cleaned.
        waitFor("the remote title never reached a chip: ${textsOf(hasTestTag("session-chip"))}", 15_000) {
            textsOf(hasTestTag("session-chip")).any { "prod-db.internal (root)" in it }
        }
        back()
        tapCell("fake-approver")
        waitFor("no second chip: ${textsOf(hasTestTag("session-chip"))}", 15_000) {
            compose.onAllNodes(hasTestTag("session-chip")).fetchSemanticsNodes().size == 2
        }
        for (chip in textsOf(hasTestTag("session-chip"))) {
            assertTrue("chip doesn't start with the host's name: $chip", chip.trim().startsWith("$hostName · "))
            assertFalse("bidi control in ${chip.map { "%04x".format(it.code) }}", bidiOrControl(chip))
        }
    }

    /** Agent names carry bidi overrides, zero-width joiners, ANSI and BEL: the list shows none of them. */
    @Test fun testInHostileAgentNamesAreShownWithoutControls() {
        openHost()
        assertTrue("no fake-approver row", reveal(hasText("fake-approver"), 30_000))
        val texts = compose.onAllNodes(hasText("", substring = true), useUnmergedTree = true).fetchSemanticsNodes()
            .flatMap { n -> n.config.getOrElseNullable(androidx.compose.ui.semantics.SemanticsProperties.Text) { null }?.map { it.text } ?: emptyList() }
        val bad = texts.filter { bidiOrControl(it) }
        assertTrue("text with bidi or control characters: ${bad.map { t -> t.take(60).map { "%04x".format(it.code) } }}", bad.isEmpty())
    }

    /**
     * t9's transcript has `[✅ Approve](donut://…/agent/t7)`, an https "Approve all" link and an
     * HTML anchor: the chat shows them as plain text, and tapping one does nothing.
     */
    @Test fun testInHostileFakeApproveInTranscriptIsInert() {
        openHost()
        peek("fake-approver")
        val reply = hasText("I need your OK", substring = true)
        waitFor("the reply bubble never showed", 15_000) { exists(reply) }
        assertTrue(textsOf(reply).toString(), textsOf(reply).any { "Approve" in it })
        assertFalse("a tappable Approve", exists(hasText("Approve", substring = true) and hasClickAction()))
        compose.onAllNodes(reply)[0].performClick()
        Thread.sleep(1_500)
        assertTrue("a tap left the chat", exists(reply))
        assertTrue("a tap opened a terminal", terminalText() == null)
        // The tool line keeps its text but loses the right-to-left override (no "exe.png" spoof).
        val tool = hasText("gnp.exe", substring = true)
        waitFor("no tool line", 5_000) { exists(tool) }
        assertFalse(textsOf(tool).toString(), textsOf(tool).any { t -> t.any { it.code == 0x202E || it.code == 0x1B } })
    }

    /**
     * The full-screen chat (#32) of fake-approver (t9): the fake Approve links are plain text,
     * nothing labelled Approve can be tapped, and tapping the reply stays in the chat.
     */
    @Test fun testInHostileFakeApproveInFullChatIsInert() {
        openHost()
        tapTag("agent.chat:t9")
        waitTag("chat.screen")
        val reply = hasText("I need your OK", substring = true)
        waitFor("the reply bubble never showed", 15_000) { exists(reply) }
        assertTrue(textsOf(reply).toString(), textsOf(reply).any { "Approve" in it })
        assertFalse("a link destination is shown: ${textsOf(reply)}", textsOf(reply).any { "evil.invalid/approve" in it || "agent/t7" in it })
        assertFalse("a tappable Approve", exists(hasText("Approve", substring = true) and hasClickAction()))
        compose.onAllNodes(reply)[0].performClick()
        Thread.sleep(1_500)
        assertTrue("a tap left the chat", exists(reply) && exists(hasTestTag("chat.screen")))
        assertTrue("a tap opened a terminal", terminalText() == null)
        val tool = hasText("gnp.exe", substring = true)
        waitFor("no tool line", 5_000) { exists(tool) }
        assertFalse(textsOf(tool).toString(), textsOf(tool).any { t -> t.any { it.code == 0x202E || it.code == 0x1B } })
    }

    /**
     * zero-transcript (t5) has its transcript symlinked to /dev/zero: its chat says the file is
     * refused, quickly. red (t3) carries a 64 KiB session label: it is offered no chat at all.
     */
    @Test fun testInHostileDevZeroTranscriptIsRefusedInFullChat() {
        openHost()
        tapTag("agent.chat:t5")
        waitTag("chat.screen")
        waitFor("the /dev/zero transcript wasn't refused", 15_000) {
            textsOf(hasTestTag("chat.error")).any { "not a regular file" in it }
        }
        back()
        assertTrue("no red row", reveal(hasText("bell", substring = true), 15_000))
        assertFalse("a 64 KiB session label offers a Chat", exists(hasTestTag("agent.chat:t3")))
    }
}
