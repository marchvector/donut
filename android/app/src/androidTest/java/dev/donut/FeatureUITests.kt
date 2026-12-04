package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The agent-view features against testsshd's fake hc (ios/DonutUITests/FeatureUITests.swift and
 * StartAgentUITests.swift): t1 (acme-eng-lead) turns blocked on an AskUserQuestion list,
 * lab-box/t9 (rory) is blocked on a Bash permission, and the SFTP sandbox holds teams.json and a
 * spend.json with tokens around today.
 */
@RunWith(AndroidJUnit4::class)
class FeatureUITests : DonutTest() {
    /** Host → Layouts → pick [name] from the toolbar menu. */
    private fun openLayout(name: String) {
        openHost()
        waitText("Needs you")
        tapCell("Layouts")
        waitTag("layout-picker", 10_000)
        // The catalog loads after the screen appears; the menu is empty until then.
        waitFor("no $name in the layout menu", 15_000) {
            if (!exists(hasText(name) and hasClickAction())) {
                compose.onNodeWithTag("layout-picker").performClick()
                compose.waitForIdle()
            }
            exists(hasText(name) and hasClickAction())
        }
        compose.onAllNodes(hasText(name) and hasClickAction())[0].performClick()
    }

    private fun card(tag: String, text: String) = hasTestTag(tag) and hasText(text, substring = true)

    @Test fun testLayoutPickerKanban() {
        openLayout("Kanban")
        waitTag("layout-board", 10_000)
        waitTag("board-column-lane:blocked", 10_000)
        // Both blocked agents sit in the Blocked lane.
        for ((address, name) in listOf("t1" to "acme-eng-lead", "lab-box/t9" to "rory")) {
            waitFor("$name isn't in the Blocked lane", 10_000) {
                exists(card("board-card-$address", name) and hasAnyAncestor(hasTestTag("board-column-lane:blocked")))
            }
        }
        assertTrue("no Working lane", reveal(hasTestTag("board-column-lane:working"), 10_000))
    }

    @Test fun testWallShowsLiveScreens() {
        openLayout("Wall")
        waitTag("wall", 10_000)
        // The card's mini-screen is t1's real screen tail (its question prompt), read via hc.
        waitFor("wall card t1 never showed its screen: ${textsOf(hasTestTag("wall-card-t1"))}", 20_000) {
            exists(card("wall-card-t1", "Enter to select"))
        }
        assertTrue("no wall card for rory", reveal(hasTestTag("wall-card-lab-box/t9"), 10_000))
    }

    @Test fun testOneTapAnswers() {
        openHost()
        // t1's question: a plain option answers in one tap.
        val sqlite = hasTestTag("answer-t1-2")
        assertTrue("no one-tap answer for t1", reveal(sqlite, 30_000))
        assertTrue(textsOf(sqlite).toString(), textsOf(sqlite).any { "SQLite" in it })
        compose.onAllNodes(sqlite)[0].performClick()
        assertTrue("no Sent note", reveal(hasText("Sent \"SQLite\""), 10_000))
        // rory's Bash permission: option 2 keeps applying, so it asks a second time.
        val lasting = hasTestTag("answer-lab-box/t9-2")
        assertTrue("no one-tap answer for rory", reveal(lasting, 10_000))
        compose.onAllNodes(lasting)[0].performClick()
        val confirm = hasText("Yes, ", substring = true) and hasClickAction() and hasAnyAncestor(isDialog())
        waitFor("a lasting permission went without a second ask", 5_000) { exists(confirm) }
        compose.onNode(hasText("Cancel") and hasAnyAncestor(isDialog())).performClick()
        waitGone(confirm, "the confirm dialog didn't close", 5_000)
        // Not sent, for 3 s (a late send would show its note). The host side can't be read from
        // the emulator; tests/hostile.rs checks in the core that a refused answer sends no keys.
        val end = System.currentTimeMillis() + 3_000
        while (System.currentTimeMillis() < end) {
            assertFalse("cancel still sent", exists(hasText("Sent \"Yes", substring = true)))
            Thread.sleep(100)
        }
    }

    @Test fun testOneTapLastingPermissionConfirmedSends() {
        openHost()
        val lasting = hasTestTag("answer-lab-box/t9-2")
        assertTrue("no one-tap answer for rory", reveal(lasting, 30_000))
        compose.onAllNodes(lasting)[0].performClick()
        val confirm = hasText("Yes, ", substring = true) and hasClickAction() and hasAnyAncestor(isDialog())
        waitFor("no second ask", 5_000) { exists(confirm) }
        compose.onNode(confirm).performClick()
        assertTrue("confirming didn't send", reveal(hasText("Sent \"Yes, and always", substring = true), 10_000))
    }

    @Test fun testFocusLayoutAnswersThroughPromptAnswers() {
        openLayout("Focus")
        // The focus layout pages through blocked agents; each shows the shared one-tap answers.
        waitFor("focus panel has no one-tap answers", 15_000) {
            compose.onAllNodes(SemanticsMatcher("answer-*") { n ->
                n.config.getOrElseNullable(androidx.compose.ui.semantics.SemanticsProperties.TestTag) { null }?.startsWith("answer-") == true
            }).fetchSemanticsNodes().isNotEmpty()
        }
        assertTrue("no reply field", exists(hasTestTag("focus.reply")))
        // Answer from the focus panel: a plain (not lasting) option of whichever agent it shows,
        // and the send is confirmed there.
        val plain = listOf("answer-t1-2" to "SQLite", "answer-lab-box/t9-1" to "Yes")
            .firstOrNull { exists(hasTestTag(it.first)) } ?: error("no plain answer in the focus panel: ${screen()}")
        compose.onAllNodes(hasTestTag(plain.first))[0].performClick()
        assertTrue("the focus answer wasn't sent", reveal(hasText("Sent \"${plain.second}", substring = true), 10_000))
    }

    @Test fun testSpendView() {
        openHost()
        tapCell("Spend")
        assertTrue("no agent spend rows", reveal(hasText("Ada Ceo"), 15_000))
        // Ada Ceo spent 1,500 tokens today (the figure is formatted for the phone's locale).
        assertTrue("no 1,500 tokens today: ${screen()}", reveal(hasContentDescription("1,500 tokens today", substring = true) or
            hasContentDescription("1500 tokens today", substring = true), 5_000))
        assertFalse("spend.json not read", exists(hasText("hasn't recorded any spend", substring = true)))
    }

    @Test fun testFleetCombinesNeedsYou() {
        tapTag("open-fleet", 10_000)
        waitTag("fleet-needs-you-count", 10_000)
        waitFor("not 2 need you: ${textsOf(hasTestTag("fleet-needs-you-count"))}", 20_000) {
            textsOf(hasTestTag("fleet-needs-you-count")).any { it.trim().startsWith("2 need you") }
        }
        assertTrue("acme-eng-lead isn't in the fleet", reveal(hasText("acme-eng-lead"), 10_000))
    }

    /** Start an agent (#11): template from hc, folder over SFTP, a typed prompt; it opens in a tab. */
    @Test fun testStartAgentFromPhone() {
        openHost()
        tapTag("host.startAgent")
        tapTag("start.template", 10_000)
        tap(hasText("reviewer") and hasClickAction(), "reviewer template", 10_000)
        tapTag("start.folder", 5_000)
        tapCell("projects")
        tapCell("demo")
        tapTag("folder.use")
        waitTag("start.name", 5_000)
        compose.onNodeWithTag("start.name").performTextInput("ui-start")
        compose.onNodeWithTag("start.prompt").performTextInput("review main.rs")
        compose.onNodeWithTag("start.launch").performClick()
        // The new agent opens in a tab (testsshd's mosh ignores the attach command) …
        waitTerminal("donut mosh ok")
        // … and is on the dashboard, announced by hc's created event.
        back()
        assertTrue("ui-start isn't on the dashboard", reveal(hasText("ui-start"), 20_000))
    }
}
