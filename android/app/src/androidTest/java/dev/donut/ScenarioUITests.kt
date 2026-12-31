package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Scenario smoke tests (#17, ios/DonutUITests/ScenarioUITests.swift): each runs only when
 * scripts/android-ui-tests.sh serves its scenario, e.g.
 * `DONUT_SCENARIOS="default empty needs-you big-org" scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class ScenarioUITests : DonutTest() {
    @Test fun testInEmptyHostHasNoAgents() {
        openHost()
        // The hub is up (its Live rows are there) …
        waitText("Start agent")
        // … and an empty host has no agents at all: no Needs you, and no agent rows under Agents
        // (every agent row carries a Pin button), checked over 3 s so a late row shows.
        waitText("Agents", 10_000)
        val end = System.currentTimeMillis() + 3_000
        while (System.currentTimeMillis() < end) {
            assertFalse("an empty host has no one blocked", exists(hasText("Needs you")))
            assertFalse("an empty host lists an agent: ${screen()}", exists(hasText("Pin") and hasClickAction()))
            Thread.sleep(100)
        }
        tapCell("Shell")
        waitTerminal("donut mosh ok")
    }

    @Test fun testInNeedsYouListsEveryBlockedKind() {
        openHost()
        waitText("Needs you")
        for (name in listOf("bash-mkdir", "pick-region", "needs-login", "plan-review", "remote-perm")) {
            assertTrue("$name isn't listed", reveal(hasText(name), 20_000))
        }
    }

    /**
     * big-org's 60 agents through one of its own label layouts (team.company is just an hc label
     * now: the org view and its By team layout are gone, #70).
     */
    @Test fun testInBigOrgGroupsByALabelLayout() {
        openHost()
        waitText("Needs you")
        tapCell("Layouts")
        waitTag("layout-picker", 10_000)
        val mine = hasText("By company") and hasClickAction()
        waitFor("no By company in the layout menu", 15_000) {
            if (!exists(mine)) {
                compose.onNodeWithTag("layout-picker").performClick()
                compose.waitForIdle()
            }
            exists(mine)
        }
        assertFalse("the org's By team layout is still offered", exists(hasText("By team") and hasClickAction()))
        compose.onAllNodes(mine)[0].performClick()
        for (group in listOf("acme", "globex", "initech")) {
            assertTrue("no $group group: ${screen()}", reveal(hasText(group), 15_000))
        }
    }
}
