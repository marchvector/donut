package dev.donut

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasTestTag
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Pane and agent focus (slice 35, the twin of ios/DonutUITests/FocusUITests.swift) against the
 * herdr-plus scenario: picking a pane or a space in Spaces, or an agent in Agents, makes it the
 * focused terminal; Files and Changes follow its folder and Account's `session` card its Claude
 * session (t3 is pinned to account #1, t1 uses the default #2).
 * `DONUT_SCENARIOS=herdr-plus scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class FocusUITests : DonutTest() {
    override fun start(seed: String) {
        dev.donut.modules.files.WorkingFolder.forgetAll()
        dev.donut.modules.spaces.HerdrController.forgetAll()
        super.start(seed)
    }

    private fun state(tag: String): String? =
        compose.onAllNodes(hasTestTag(tag)).fetchSemanticsNodes().firstOrNull()?.config?.getOrNull(SemanticsProperties.StateDescription)

    private fun text(tag: String) = textsOf(hasTestTag(tag)).joinToString(" ")

    private fun openMore(id: String) {
        tapTag("shell.tab.more")
        tapTag("more.$id")
    }

    private fun waitFolder(module: String, path: String) =
        waitFor("$module doesn't follow the focus to $path: ${state("$module.folder")}", 15_000) { state("$module.folder") == path }

    @Test fun testInHerdrPlusPickedPaneOrAgentIsTheFocus() {
        openHost()
        waitFor("no phone shell (a tablet shows these side by side)", 15_000) { exists(hasTestTag("shell.tab.spaces")) }
        tapTag("shell.tab.spaces")
        waitTag("spaces.row.api", 20_000)
        // A pane picked in Spaces: t3, whose Claude session is pinned to account #1.
        if (!exists(hasTestTag("spaces.pane.Rotate the session keys"))) tapTag("spaces.tabs.api")
        assertTrue("the api tab's panes", reveal(hasTestTag("spaces.pane.Rotate the session keys")))
        tapTag("spaces.pane.Rotate the session keys")
        openMore("account")
        waitTag("account.title", 20_000)
        waitFor("the card doesn't follow t3's session: ${text("account.title")}", 20_000) { text("account.title").lowercase().contains("session") }
        waitTag("account.note", 10_000)
        assertTrue(text("account.note"), text("account.note").contains("default is #2"))
        back()
        tapTag("more.files")
        waitFolder("files", "/home/fake/src/api")
        back()
        // A space picked: its pane, t5 in web.
        tapTag("shell.tab.spaces")
        assertTrue(reveal(hasTestTag("spaces.row.web")))
        tapTag("spaces.row.web")
        openMore("changes")
        waitFolder("changes", "/home/fake/src/web")
        back()
        // An agent picked in Agents (it opens its terminal): t1, on the default account.
        tapTag("shell.tab.agents")
        assertTrue(reveal(hasTestTag("agents.row.t1")))
        tapTag("agents.row.t1")
        waitFor("t1's terminal didn't open", 15_000) { !exists(hasTestTag("shell.tab.agents")) }
        back()
        openMore("files")
        waitFolder("files", "/home/fake/src/api/server")
        back()
        tapTag("more.account")
        waitTag("account.label", 20_000)
        waitFor("the card doesn't follow t1 to the default: ${text("account.label")} ${text("account.note")}", 20_000) {
            text("account.label").trim() == "main" && !text("account.note").contains("pinned")
        }
        assertTrue(text("account.title"), text("account.title").lowercase().contains("session"))
        // Leave the api space's tab list closed, as the other herdr-plus tests expect (phone-local
        // choices are saved, and the app's process outlives each test).
        back()
        tapTag("shell.tab.spaces")
        waitTag("spaces.row.api", 10_000)
        if (exists(hasTestTag("spaces.tab.server"))) tapTag("spaces.tabs.api")
        waitGone(hasTestTag("spaces.tab.server"), "the api tab list stayed open")
    }
}
