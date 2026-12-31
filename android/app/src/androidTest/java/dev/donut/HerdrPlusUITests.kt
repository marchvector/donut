package dev.donut

import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The Spaces and Agents modules (#72, ios/DonutUITests/HerdrPlusUITests.swift) against the
 * herdr-plus scenario's herdr-app layout: `DONUT_SCENARIOS=herdr-plus scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class HerdrPlusUITests : DonutTest() {
    /** The host open on one of the phone's tabs (a tablet shows the modules in its columns). */
    private fun openHerdrTab(tab: String) {
        openHost()
        waitFor("no shell", 15_000) { exists(hasTestTag("shell.tab.$tab")) || exists(hasTestTag("shell.column.left")) }
        if (exists(hasTestTag("shell.tab.$tab"))) tapTag("shell.tab.$tab")
    }

    private fun text(tag: String) = textsOf(hasTestTag(tag)).joinToString(" ")

    @Test fun testInHerdrPlusSpacesShowGitNestingAndTabs() {
        openHerdrTab("spaces")
        waitTag("spaces.row.api", 20_000)
        waitTag("spaces.git.api", 20_000)
        assertTrue(text("spaces.git.api"), text("spaces.git.api").contains("acme-api · spike"))
        assertTrue("lab's space", reveal(hasTestTag("spaces.row.gpu")))
        assertTrue("docs nested under web", reveal(hasTestTag("spaces.row.docs")))
        tapTag("spaces.fold.web")
        waitGone(hasTestTag("spaces.row.docs"), "docs folded away")
        tapTag("spaces.fold.web")
        waitTag("spaces.row.docs")
        assertFalse(exists(hasTestTag("spaces.tab.server")))
        tapTag("spaces.tabs.api")
        waitTag("spaces.tab.server")
        assertTrue("the split tab's panes", exists(hasTestTag("spaces.pane.zsh")))
    }

    @Test fun testInHerdrPlusAgentsSortHelpersAndPins() {
        openHerdrTab("agents")
        waitTag("agents.header", 20_000)
        val header = text("agents.header")
        assertTrue(header, header.contains("Agents 4") && header.contains("1 needs you"))
        assertTrue(exists(hasTestTag("agents.group.Needs you")))
        assertTrue("the blocked agent", exists(hasTestTag("agents.row.t3")))
        assertTrue("nested under t3 by its label", exists(hasTestTag("agents.row.t4")))
        assertTrue("t1's helper", reveal(hasTestTag("agents.row.t7")))
        tapTag("agents.fold.t1")
        waitGone(hasTestTag("agents.row.t7"), "helpers folded")
        // A pin is a label on the host: it comes back with t1 in Pinned.
        tapTag("agents.pin.t1")
        waitFor("t1 pinned", 10_000) { exists(hasTestTag("agents.pin.t1") and hasContentDescription("Unpin")) }
        assertTrue("the host's own tools stay reachable", reveal(hasTestTag("agents.hostTools")))
    }
}
