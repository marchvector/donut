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

    @Test fun testInEmptyHostSpendAndCompanyAreEmptyStates() {
        openHost()
        tapCell("Spend")
        // No teams.json: a clear message, not a spinner forever or an error's debug text.
        waitFor("Spend is still loading", 15_000) { !exists(hasText("Loading spend…")) }
        waitText("teams.json not found", 5_000, substring = true)
        assertFalse(exists(hasText("detail=", substring = true)))
        back()
        tapCell("Company")
        waitFor("Company is still loading", 15_000) { !exists(hasText("Loading org…")) }
        waitText("teams.json not found", 5_000, substring = true)
        assertFalse(exists(hasText("detail=", substring = true)))
    }

    @Test fun testInNeedsYouListsEveryBlockedKind() {
        openHost()
        waitText("Needs you")
        for (name in listOf("bash-mkdir", "pick-region", "needs-login", "plan-review", "remote-perm")) {
            assertTrue("$name isn't listed", reveal(hasText(name), 20_000))
        }
    }

    @Test fun testInBigOrgShowsEveryCompany() {
        openHost()
        tapCell("Company")
        // One company at a time; the others are chips above it.
        for (company in listOf("Acme Robotics", "Globex Labs", "Initech")) {
            tap(hasText(company) and hasClickAction(), "$company in the company picker", 15_000)
            waitFor("$company didn't open", 5_000) {
                compose.onAllNodes(hasText(company)).fetchSemanticsNodes().size >= 2 // its chip and its heading
            }
        }
    }
}
