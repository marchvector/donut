package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The scenarios that had no Android test of their own (#29), the twin of
 * ios/DonutUITests/ScenarioTimelineUITests.swift: each `testIn<Scenario>…` checks from the screen
 * what its scenario promises (tools/testsshd/scenarios/<name>.json). Timeline times count from the
 * moment the host screen subscribes. Run e.g.
 * `DONUT_SCENARIOS="live repos multi-host#alpha multi-host#beta multi-host#gamma older-hc newer-hc future-hc" scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class ScenarioTimelineUITests : DonutTest() {
    private fun waitRow(name: String, what: String, timeoutMs: Long, says: (String) -> Boolean) =
        waitFor(what, timeoutMs, { "; row: \"${rowText(name)}\"" }) { exists(agentRow(name)) && says(rowText(name)) }

    // ---- live

    /**
     * live.json: builder turns blocked at 2 s and working again at 5 s; reviewer's block at 3 s is
     * never sent, so it only shows after the client notices the gap (4 s) and re-subscribes; a
     * scout is created at 6 s and removed at 9.5 s; builder is done at 8 s; reviewer's dropped
     * "done" at 10 s lands through the snapshot after the 11 s heartbeat's gap.
     */
    @Test fun testInLiveTimelineShowsBlockedWorkingDoneAndTheScout() {
        openHost()
        waitFor("the dashboard never filled", 15_000) { exists(agentRow("builder")) }
        waitRow("builder", "builder never showed blocked", 8_000) { "blocked" in it }
        assertTrue("builder is blocked but Needs you isn't shown", exists(hasText("Needs you")))
        // The dropped event: reviewer is blocked only in the snapshot after the gap.
        waitRow("reviewer", "reviewer's block (a dropped event) never showed after the re-subscribe", 15_000) { "blocked" in it }
        waitFor("the scout created at 6 s never appeared", 10_000) { exists(agentRow("scout")) }
        waitRow("builder", "builder never showed done", 10_000) { "done" in it }
        waitGone(agentRow("scout"), "the scout removed at 9.5 s is still listed", 10_000)
        waitRow("reviewer", "reviewer never showed done", 15_000) { "done" in it }
        assertFalse("no one is blocked at the end: ${screen()}", exists(hasText("Needs you")))
    }

    // ---- repos

    /**
     * repos.json: the By repo layout groups agents by their real git repo with the branch on each
     * card (beta is on feature/login); alpha-agent's Changes lists the files its transcript
     * edited, and a diff is git's, from the sandbox repo.
     */
    @Test fun testInReposBranchesAndChangesComeFromTheRealRepos() {
        openHost()
        waitFor("no alpha-agent row", 15_000) { exists(agentRow("alpha-agent")) }
        tapCell("Layouts")
        val byRepo = hasText("By repo") and hasClickActionOrParent()
        waitFor("no By repo layout in the picker", 15_000) {
            if (!exists(byRepo)) runCatching { compose.onAllNodes(hasTestTag("layout-picker"))[0].performClick() }
            exists(byRepo)
        }
        compose.onAllNodes(byRepo)[0].performClick()
        assertTrue("beta's branch isn't on its card", reveal(hasText("⎇ feature/login", substring = true), 20_000))
        assertTrue("alpha's branch isn't on its card", reveal(hasText("⎇ main", substring = true), 10_000))
        assertTrue("the agent outside any repo is missing", reveal(hasText("loose-agent"), 10_000))
        back()

        peek("alpha-agent")
        tap(hasText("Changes") and hasClickActionOrParent(), "alpha-agent's Changes", 5_000)
        waitText("app.py", 15_000)
        assertTrue("Changes doesn't list notes/new.md", exists(hasText("new.md")))
        tapCell("app.py")
        waitText("hello, donut", 15_000, substring = true)
    }

    // ---- multi-host

    /** multi-host#alpha: this host's own agents and files, none of beta's. */
    @Test fun testInMultiHostAlphaShowsOnlyAlphasAgentsAndFiles() {
        openHost()
        waitText("Needs you", 15_000)
        waitRow("alpha-lead", "alpha-lead isn't blocked", 10_000) { "blocked" in it }
        assertTrue(reveal(agentRow("alpha-dev"), 10_000) && reveal(agentRow("alpha-ops"), 10_000))
        assertFalse("another host's agent on alpha", exists(hasText("beta-builder")))
        tapCell("Files")
        waitText("alpha.txt", 15_000)
    }

    /** multi-host#beta: its blocked permission, and only its own agents and files. */
    @Test fun testInMultiHostBetaShowsItsAgentsAndFiles() {
        openHost()
        waitText("Needs you", 15_000)
        waitRow("beta-builder", "beta-builder isn't blocked on a permission", 10_000) { "blocked · permission" in it }
        assertTrue(reveal(agentRow("beta-tester"), 10_000))
        assertFalse("another host's agent on beta", exists(hasText("alpha-lead")))
        tapCell("Files")
        waitText("README.md", 15_000)
        assertFalse("alpha's file on beta", exists(hasText("alpha.txt")))
    }

    /**
     * multi-host#gamma: a plain SSH box with no hc. The host says so (not an error, not a
     * spinner), lists no agents, and the shell and Files still work.
     */
    @Test fun testInMultiHostGammaHasNoHcButShellAndFilesWork() {
        openHost()
        waitText("No herdr on this host", 20_000, substring = true)
        assertFalse("a host without hc shows Needs you", exists(hasText("Needs you")))
        assertFalse("a host without hc lists agents: ${screen()}", exists(hasText("Pin") and hasClickAction()))
        tapCell("Shell")
        waitTerminal("donut mosh ok", 20_000)
        back()
        tapCell("Files")
        waitText("README.md", 15_000)
        assertFalse("another host's file on gamma", exists(hasText("alpha.txt")))
    }

    // ---- hc version skew

    /**
     * older-hc / newer-hc: the host says its hc speaks another protocol generation (update donut
     * or hc), lists no agents, and the shell still works.
     */
    private fun skewSaysSoAndTheShellWorks(agent: String) {
        openHost()
        waitText("different protocol generation", 20_000, substring = true)
        assertTrue("the skew message doesn't say what to update: ${screen()}", exists(hasText("update donut or hc", substring = true)))
        assertFalse("an agent of an hc donut can't speak to is listed", exists(hasText(agent)))
        assertFalse("the skew is shown as a debug error: ${screen()}", exists(hasText("detail=", substring = true)))
        tapCell("Shell")
        waitTerminal("donut mosh ok", 20_000)
    }

    @Test fun testInOlderHcSaysSoAndTheShellStillWorks() = skewSaysSoAndTheShellWorks("old-timer")

    @Test fun testInNewerHcSaysSoAndTheShellStillWorks() = skewSaysSoAndTheShellWorks("tomorrow")

    /**
     * future-hc: unknown fields, states, kinds and event types never blank the list or raise a
     * problem line; the created event after them lands, and navigator's question at 2.7 s shows.
     */
    @Test fun testInFutureHcUnknownDataNeverBlanksTheDashboard() {
        openHost()
        waitFor("the dashboard never filled", 15_000) { exists(agentRow("navigator")) }
        waitFor("the created event after unknown ones never landed", 10_000) { reveal(agentRow("newcomer"), 500) }
        waitRow("navigator", "navigator's question never showed", 10_000) { "blocked" in it }
        assertFalse("an unknown terminal state is shown as a live agent", exists(hasText("sleeper")))
        assertFalse("unknown data made the hub resubscribe: ${screen()}", exists(hasText("resubscribing", substring = true)))
        assertTrue(reveal(agentRow("dreamer"), 5_000) && reveal(agentRow("asker"), 5_000))
    }
}
