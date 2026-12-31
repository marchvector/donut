package dev.donut

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The Files and Changes modules (#75, ios/DonutUITests/FilesChangesUITests.swift) against
 * testsshd's `changes` scenario, whose repos are real:
 * `scripts/android-ui-tests.sh --scenario changes`. The focused agent works in work/app/src
 * (space "app"); work/fresh is space "fresh" on branch spike; notes is a plain folder.
 * `testInRepos…` runs on the repos scenario (an agent with a Claude transcript).
 */
@RunWith(AndroidJUnit4::class)
class FilesChangesUITests : DonutTest() {
    // One test's picked folder must not carry into the next (iOS relaunches the app per test).
    override fun start(seed: String) {
        dev.donut.modules.files.WorkingFolder.forgetAll()
        dev.donut.modules.spaces.HerdrController.forgetAll()
        super.start(seed)
    }

    /** A More-tab module on a phone, the shell's side panel on a tablet. */
    private fun openSideModule(id: String) {
        waitFor("no More tab and no side button", 15_000) { exists(hasTestTag("shell.tab.more")) || exists(hasTestTag("shell.side.$id")) }
        if (exists(hasTestTag("shell.tab.more"))) {
            tapTag("shell.tab.more")
            tapTag("more.$id")
        } else {
            tapTag("shell.side.$id")
        }
        waitTag("module.$id", 20_000)
    }

    /** Pick a folder from a module's folder menu by the end of its path. */
    private fun pickFolder(module: String, suffix: String) {
        tapTag("$module.folder")
        val item = SemanticsMatcher("folder ending $suffix") { n ->
            n.config.getOrNull(SemanticsProperties.TestTag)?.let { it.startsWith("$module.folder.") && it.endsWith(suffix) } == true
        }
        waitFor("no folder ending $suffix in the menu", 10_000) { exists(item) }
        compose.onAllNodes(item)[0].performClick()
    }

    private fun text(tag: String) = textsOf(hasTestTag(tag)).firstOrNull()?.trim() ?: ""

    @Test fun testInChangesFilesFollowTheFocusedFolderWithGitMarks() {
        openHost()
        openSideModule("files")
        waitTag("files.entry.app.py", 20_000)
        waitTag("files.mark.app.py", 20_000)
        assertTrue(text("files.mark.app.py"), text("files.mark.app.py").contains("M"))
        assertTrue(text("files.branch"), text("files.branch").contains("main"))
        pickFolder("files", "/notes")
        waitTag("files.entry.todo.md", 15_000)
        assertFalse("no repo: no marks", exists(hasTestTag("files.mark.todo.md")))
        tapTag("files.entry.todo.md")
        waitTag("editor", 15_000)
    }

    @Test fun testInChangesListsDiffsAndCommitsAfterAsking() {
        openHost()
        openSideModule("changes")
        waitTag("changes.count", 20_000)
        assertTrue(text("changes.count"), text("changes.count").contains("3 files"))
        for (f in listOf("src/app.py", "old.txt", "notes/new.md")) assertTrue("no $f", exists(hasTestTag("changes.file.$f")))
        tapTag("changes.file.src/app.py")
        waitText("hello, donut", 15_000, substring = true)
        pressBack()
        waitGone(hasTestTag("diff.screen"), "the diff didn't close")

        assertTrue(reveal(hasTestTag("changes.commit")))
        compose.onNodeWithTag("changes.commit").assertIsNotEnabled()
        compose.onNodeWithTag("changes.message").performTextInput("chore: from the phone's \"Changes\"")
        tapTag("changes.commit")
        waitText("Commit all 3 changes?", 5_000)
        tapTag("changes.cancel")
        assertFalse(exists(hasTestTag("changes.result")))
        tapTag("changes.commit")
        tapTag("changes.confirm", 5_000)
        waitTag("changes.result", 30_000)
        assertTrue(text("changes.result"), text("changes.result").startsWith("Committed "))
        waitTag("changes.clean", 15_000)
    }

    @Test fun testInChangesFollowsAPickedFolder() {
        openHost()
        openSideModule("changes")
        waitTag("changes.count", 20_000)
        pickFolder("changes", "/work/fresh")
        waitFor("fresh's branch isn't shown", 15_000) { text("changes.branch").contains("spike") }
        assertTrue(exists(hasTestTag("changes.file.Cargo.toml")))
        pickFolder("changes", "/notes")
        waitTag("changes.problem", 15_000)
        assertTrue(text("changes.problem").contains("Not a git repository"))
    }

    /** A diff with two hunks draws both (long.txt is edited at lines 3 and 28), as iOS checks. */
    @Test fun testInChangesDiffDrawsEveryHunk() {
        openHost()
        openSideModule("changes")
        waitTag("changes.count", 20_000)
        pickFolder("changes", "/work/fresh")
        waitTag("changes.file.long.txt", 15_000)
        tapTag("changes.file.long.txt")
        waitFor("the first hunk", 15_000) { exists(hasText("line 3 is new", substring = true)) }
        assertTrue("the second hunk's line doesn't draw", reveal(hasText("line 28 is new", substring = true)))
    }

    @Test fun testInChangesShowsNoAgentEditsWithoutATranscript() {
        openHost()
        openSideModule("changes")
        waitTag("changes.count", 20_000)
        assertFalse("no agent has a Claude transcript here", exists(hasTestTag("changes.mode")))
    }

    @Test fun testInReposChangesKeepsAgentEdits() {
        openHost()
        openSideModule("changes")
        waitTag("changes.mode", 20_000)
        tapTag("changes.mode.agents")
        tapTag("changes.agent.alpha-agent", 10_000)
        waitText("app.py", 15_000)
    }
}
