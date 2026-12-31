package dev.donut

import androidx.compose.ui.test.hasTestTag
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The Tabs and Panes modules (#73, ios/DonutUITests/HerdrPlusTabsUITests.swift) against the
 * herdr-plus scenario: `DONUT_SCENARIOS=herdr-plus scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class HerdrPlusTabsUITests : DonutTest() {
    /** The Spaces tab's Tabs or Panes module (a segment on a phone; a column on a tablet). */
    private fun openHerdrModule(id: String) {
        openHost()
        waitFor("no shell", 15_000) { exists(hasTestTag("shell.tab.spaces")) || exists(hasTestTag("shell.column.left")) }
        if (exists(hasTestTag("shell.tab.spaces"))) tapTag("shell.tab.spaces")
        waitTag("spaces.row.api", 20_000)
        tapTag("spaces.row.api")
        if (exists(hasTestTag("shell.pick.$id"))) tapTag("shell.pick.$id")
    }

    @Test fun testInHerdrPlusTabStripAndPaneSwitcher() {
        openHerdrModule("tabs")
        waitTag("tabs.tab.server")
        assertTrue("an unnamed tab reads as its agent", exists(hasTestTag("tabs.tab.Write the migration")))
        assertTrue("the split server tab's pane switcher", exists(hasTestTag("tabs.panes")))
        tapTag("tabs.tab.Write the migration")
        waitGone(hasTestTag("tabs.panes"), "one pane: no switcher")
        tapTag("tabs.tab.server")
        if (exists(hasTestTag("shell.pick.panes"))) tapTag("shell.pick.panes")
        for (label in listOf("Fix the login flow", "zsh", "Rotate the session keys")) {
            assertTrue("no header for $label", reveal(hasTestTag("panes.header.$label")))
        }
        assertTrue(exists(hasTestTag("panes.zoom.zsh")))
    }

    @Test fun testInHerdrPlusNewTabJoinsTheSpace() {
        openHerdrModule("tabs")
        waitTag("tabs.tab.server")
        assertFalse(exists(hasTestTag("tabs.tab.zsh")))
        tapTag("tabs.new")
        tapTag("tabs.new.shell")
        waitTag("tabs.tab.zsh")
        waitGone(hasTestTag("tabs.pending"), "adopted into the layout", 15_000)
        assertFalse(exists(hasTestTag("herdr.actionProblem")))
    }
}
