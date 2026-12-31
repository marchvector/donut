package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The Work modules (#76 GitHub, ios/DonutUITests/WorkUITests.swift) against testsshd's fake gh
 * (tools/testsshd/src/fakes/github.rs). `testInWork<Host>…` run only on that host of the work
 * scenario, e.g. `DONUT_SCENARIOS="work#ready work#relocked work#hostile" scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class WorkUITests : DonutTest() {
    /** The Work panel: the phone's Work tab; a tablet shows its right column already. */
    private fun openWork() {
        waitFor("no Work tab and no Work column", 15_000) { exists(hasTestTag("shell.tab.work")) || exists(hasTestTag("shell.column.right")) }
        if (exists(hasTestTag("shell.tab.work"))) tapTag("shell.tab.work")
    }

    @Test fun testInWorkReadyListsSearchesAndSends() {
        openHost()
        openWork()
        waitTag("github.pr.acme-labs/rocket#12", 30_000)
        waitText("Add the countdown widget")
        waitText("Approved")
        assertTrue(exists(hasTestTag("github.pr.acme-labs/fuel#15")))
        assertFalse("16 doesn't involve you", exists(hasTestTag("github.pr.acme-labs/fuel#16")))

        // The details: reviews, requested reviewers.
        tapTag("github.pr.acme-labs/rocket#12")
        waitTag("github.detail.title", 20_000)
        assertTrue(reveal(hasTestTag("github.detail.requested")))
        waitText("cy-m, launch-team")
        tapTag("github.detail.done")

        // Send to agent.
        tapTag("github.send.acme-labs/rocket#12")
        waitTag("work.send.go")
        compose.onNodeWithTag("work.send.prompt").performTextInput("Fix the failing check")
        tapTag("work.send.go")
        waitFor("sent: the dialog closes", 15_000) { !exists(hasTestTag("work.send.go")) }

        // Issues, Watched with nothing watched, then a search.
        tapTag("github.kind.issues")
        waitTag("github.issue.acme-labs/rocket#4", 20_000)
        tapTag("github.kind.prs")
        tapTag("github.view.watched")
        waitText("No watched repos yet", 20_000)
        tapTag("github.view.mine")
        compose.onNodeWithTag("github.search").performTextInput("acme-labs/fuel")
        compose.onNodeWithTag("github.search").performImeAction()
        waitTag("github.pr.acme-labs/fuel#16", 20_000)
    }

    @Test fun testInWorkRelockedSaysToUnlockTheKeychain() {
        openHost()
        openWork()
        waitText("The keychain is locked", 30_000)
        waitText("security unlock-keychain")
        waitTag("work.retry")
    }

    @Test fun testInWorkHostileShowsOnlyCleanText() {
        openHost()
        openWork()
        waitTag("github.pr.acme-labs/rocket#66", 30_000)
        assertFalse("a bad repo is dropped", exists(hasTestTag("github.pr.../../etc#68")))
        val hidden = Regex("[\\u0000-\\u001F\\u007F-\\u009F\\u202A-\\u202E\\u2066-\\u2069\\u200B\\uFEFF]")
        for (t in textsOf(hasText("", substring = true))) assertFalse("hidden characters reached the screen: $t", hidden.containsMatchIn(t))
    }
}
