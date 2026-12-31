package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * hc restarts, terminals that go away and scale (#22), the twin of
 * ios/DonutUITests/SkewUITests.swift. Each runs only against its scenario (`testIn<Scenario>…`),
 * e.g. `DONUT_SCENARIOS="restart removed scale" scripts/android-ui-tests.sh`. Timeline times are
 * from the moment the host screen subscribes (tools/testsshd/scenarios).
 */
@RunWith(AndroidJUnit4::class)
class SkewUITests : DonutTest() {
    // ---- restart

    /**
     * restart.json: two gaps, then hc restarts at 6.1 s and renumbers (builder t1 → t2), and
     * builder turns blocked at 6.7 s. The dashboard comes back with builder in Needs you, the
     * trouble line goes away, and Peek reads builder at its new address.
     */
    @Test fun testInRestartDashboardRecoversAndFollowsTheNewAddresses() {
        openHost()
        waitText("builder", 15_000)
        waitText("Needs you", 25_000)
        assertTrue("a restart must not drop the other agents", reveal(hasText("reviewer"), 5_000))
        // The hub's trouble line ("hc events channel closed", "… gap; resubscribing") clears.
        val trouble = hasText("hc events channel", substring = true) or hasText("resubscribing", substring = true)
        waitGone(trouble, "the restart's trouble line stayed: ${textsOf(trouble)}", 10_000)
        // Peek uses builder's address after the restart (t2), not the one it had (now reviewer's).
        peek("builder")
        waitText("fake screen of t2", 10_000, substring = true)
        assertFalse("Peek failed after the restart", exists(hasText("Couldn't read the screen", substring = true)))
    }

    // ---- removed while viewed

    /**
     * removed.json: doomed (t1) is removed at 12 s while its terminal is open. The attach ends
     * with hc's note instead of hanging or crashing, and back on the host doomed is gone while
     * survivor stays.
     */
    @Test fun testInRemovedTerminalRemovedWhileViewed() {
        openHost()
        tapCell("doomed", 15_000)
        waitTerminal("donut mosh ok", 20_000)
        waitTerminal("t1 was removed", 30_000)
        back()
        waitText("survivor", 10_000)
        waitGone(hasText("doomed"), "doomed is still listed after its removal", 10_000)
    }

    /**
     * doomed's full-screen chat (#32) is open when it is removed at 12 s: the chat keeps
     * refreshing, so the removal reaches it without a tap, and it says so.
     */
    @Test fun testInRemovedChatScreenOfARemovedAgent() {
        openHost()
        tapTag("agent.chat:t1", 15_000)
        waitTag("chat.screen")
        waitText("doomed is gone", 30_000, substring = true)
        waitFor("the chat never said the terminal is gone", 15_000) {
            textsOf(hasTestTag("chat.error")).any { "no such terminal" in it }
        }
        assertTrue("the title lost the agent's name", exists(hasText("doomed") and hasAnyAncestor(hasTestTag("chat.screen"))))
        back()
        waitGone(hasTestTag("chat.screen"), "Back didn't leave the chat", 5_000)
        waitText("survivor", 10_000)
        waitGone(hasText("doomed"), "doomed is still listed after its removal", 10_000)
    }

    /**
     * doomed's peek is open when it is removed: the sheet says so instead of showing a removed
     * agent as if it were live, and the app stays usable.
     */
    @Test fun testInRemovedPeekOfARemovedAgent() {
        openHost()
        peek("doomed")
        tapCell("Screen", 5_000) // it has a transcript, so the sheet opens on its chat
        waitText("fake screen of t1", 10_000, substring = true)
        waitText("doomed is gone", 30_000, substring = true)
        pressBack()
        waitGone(hasText("doomed is gone", substring = true), "the sheet didn't close", 5_000)
        waitGone(hasText("doomed"), "doomed is still listed after its removal", 10_000)
        // wrapped-up finishes at 14 s and leaves the list too; survivor is untouched.
        waitGone(hasText("wrapped-up"), "a finished agent stayed in the list", 15_000)
        assertTrue(exists(hasText("survivor")))
        assertFalse("an agent that finished before we connected is not live", exists(hasText("finished-job")))
    }

    // ---- scale

    /**
     * scale.json: 1,000 terminals, 200 agents, 20 blocked; from 3 s, 20 status events a second
     * for 30 s. The dashboard fills within a budget, and while the churn runs scrolling the list,
     * opening Layouts and opening an agent stay within theirs.
     */
    @Test fun testInScaleDashboardStaysResponsiveUnderChurn() {
        val start = System.currentTimeMillis()
        openHost()
        waitText("Needs you", 20_000)
        waitText("agent-0", 10_000, substring = true)
        // Filled: the last of the 200 agents (agent-0001 … agent-0200) is in the list too, not only the first few rows.
        assertTrue("agent-0200 (the last of 200) never appeared: the dashboard didn't fill", reveal(hasText("agent-0200"), 15_000))
        val filled = (System.currentTimeMillis() - start) / 1000.0
        assertTrue("1,000 terminals took ${filled}s to show", filled < 25)

        // Scroll the 200-agent list during churn, down and back, three times; each within budget.
        val list = hasScrollToNodeAction()
        repeat(3) { i ->
            val t0 = System.currentTimeMillis()
            compose.onAllNodes(list)[0].performTouchInput { swipeUp(durationMillis = 150) }
            compose.onAllNodes(list)[0].performTouchInput { swipeUp(durationMillis = 150) }
            compose.onAllNodes(list)[0].performTouchInput { swipeDown(durationMillis = 150) }
            compose.onAllNodes(list)[0].performTouchInput { swipeDown(durationMillis = 150) }
            compose.waitForIdle()
            val s = (System.currentTimeMillis() - t0) / 1000.0
            assertTrue("scroll iteration $i took ${s}s under churn", s < 8)
        }

        // Layouts re-renders on every agent change: under churn it must still show, not an
        // error from its own cancelled renders (or a crash).
        compose.onAllNodes(list)[0].performScrollToIndex(0)
        tapCell("Layouts")
        // It settles on the default layout (agents by status), not "Rendering…" forever, a blank
        // screen, or an error from its own cancelled renders.
        waitFor("Layouts never rendered under churn", 15_000) { !exists(hasText("Rendering…")) && exists(hasText("Blocked")) }
        val cancelled = hasText("cancel", substring = true, ignoreCase = true)
        val end = System.currentTimeMillis() + 4_000
        while (System.currentTimeMillis() < end) {
            assertFalse("Layouts showed a cancelled render as an error: ${screen()}", exists(cancelled))
            assertFalse("Layouts went back to rendering under churn", exists(hasText("Rendering…")))
            Thread.sleep(50)
        }
        back()

        // Opening an agent's terminal from the churning list still responds. Whichever agent row is
        // on screen: every agent churns, so a named one may have moved anywhere in the list.
        val row = hasText("agent-0", substring = true) and hasClickActionOrParent()
        assertTrue("no agent row on screen", reveal(row, 10_000))
        val opened = System.currentTimeMillis()
        compose.onAllNodes(row)[0].performClick()
        waitTerminal("donut mosh ok", 20_000)
        assertTrue("opening an agent under churn was too slow", System.currentTimeMillis() - opened < 15_000)
    }
}
