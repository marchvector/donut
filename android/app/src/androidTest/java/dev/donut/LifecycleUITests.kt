package dev.donut

import android.content.pm.ActivityInfo
import androidx.compose.ui.test.*
import androidx.lifecycle.Lifecycle
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * App lifecycle (#26), the twin of ios/DonutUITests/LifecycleUITests.swift: background and
 * resume past a dead TCP connection, finish and relaunch, a configuration change that recreates
 * the activity, and rotation. The background tests need the fleet's `flaky` server (it drops
 * every TCP connection 20 s in, with no goodbye), so run with `scripts/android-ui-tests.sh --fleet`.
 */
@RunWith(AndroidJUnit4::class)
class LifecycleUITests : DonutTest() {
    private fun stamp(prefix: String) = "$prefix-${System.currentTimeMillis() / 1000}"

    /** The last `[resize CxR]` testsshd's SSH shell printed (it does on every window change). */
    private fun lastRemoteSize(): Pair<Int, Int>? =
        Regex("\\[resize (\\d+)x(\\d+)]").findAll(terminalText() ?: "").lastOrNull()?.let {
            it.groupValues[1].toInt() to it.groupValues[2].toInt()
        }

    /** Wait until testsshd has heard no new window size for 1.5 s. */
    private fun settle() {
        var last = lastRemoteSize()
        var since = System.currentTimeMillis()
        waitFor("the window size never settled (last ${lastRemoteSize()})", 15_000) {
            val now = lastRemoteSize()
            if (now != last) { last = now; since = System.currentTimeMillis() }
            System.currentTimeMillis() - since > 1_500
        }
    }

    /** Stopped (the user went Home) for [seconds], then back in front. */
    private fun background(seconds: Long) {
        activity!!.moveToState(Lifecycle.State.CREATED)
        Thread.sleep(seconds * 1000)
        activity!!.moveToState(Lifecycle.State.RESUMED)
        compose.waitForIdle()
    }

    /** hc answers: a peek reads acme-eng-lead's screen (t1) over the feed. */
    private fun assertHcAnswers() {
        peek("acme-eng-lead")
        tapCell("Screen", 5_000) // it has a transcript, so the sheet opens on its chat
        waitText("fake screen of t1", 15_000, substring = true)
        pressBack()
    }

    private fun relaunchOn(s: Server, useMosh: Boolean = true) = launch(seed(s.port, s.pin, useMosh))

    // ---- background → resume

    /**
     * Away past the death of every TCP connection: the mosh shell is the same session (what was
     * on screen is still there, typing still echoes) and the host screen's hc feed reconnects by
     * itself instead of sitting on "SSH connection closed".
     */
    @Test fun testBackgroundResumeMoshSurvivesAndHubReconnects() {
        relaunchOn(requireFleet("flaky"))
        openHost()
        assertHubLive()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        val before = stamp("before-bg")
        typeInTerminal("$before\n")
        waitTerminal(before)

        background(30)

        waitTerminal(before, 20_000)
        settleTerminal()
        typeInTerminal("after-bg\n")
        waitTerminal("after-bg", 20_000)
        assertFalse("mosh should ride out a dead TCP connection", exists(hasText("Reconnect")))

        back()
        Thread.sleep(3_000) // the core notices the dead connection
        waitGone(hasText("SSH connection closed"), "the hc feed sat on its dead connection", 20_000)
        assertHubLive()
        assertHcAnswers()
    }

    /**
     * A plain SSH (no mosh) shell can't survive its TCP connection: after the resume it says so
     * and offers Reconnect, and Reconnect gives a working new shell.
     */
    @Test fun testBackgroundResumeSshOffersReconnect() {
        relaunchOn(requireFleet("flaky"), useMosh = false)
        openHost()
        tapCell("Shell")
        waitTerminal("donut testsshd")
        val before = stamp("ssh-before")
        typeInTerminal("$before\n")
        waitTerminal(before)

        background(30)

        waitText("Reconnect", 20_000)
        tapCell("Reconnect")
        waitFor("Reconnect should start a new shell", 20_000, { "; had: ${terminalText()}" }) {
            val t = terminalText() ?: ""
            "donut testsshd" in t && before !in t
        }
        typeInTerminal("ssh-after\n")
        waitTerminal("ssh-after")
    }

    // ---- finish → relaunch

    /** Finished with a live shell and hub: the next launch connects afresh and comes up live. */
    @Test fun testFinishAndRelaunchConnectsFresh() {
        openShell()
        val marker = stamp("finished")
        typeInTerminal("$marker\n")
        waitTerminal(marker)
        activity!!.close()
        activity = null

        setUp()
        openHost()
        assertHubLive()
        assertHcAnswers()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        assertFalse("a relaunch showed the finished session's screen", (terminalText() ?: "").contains(marker))
        typeInTerminal("relaunched\n")
        waitTerminal("relaunched")
    }

    // ---- configuration change

    /**
     * A configuration change the app doesn't handle itself (dark mode, font size, language)
     * recreates the activity: the open terminal comes back with the same session, not the host
     * list with the session left running where nothing can reach it.
     */
    @Test fun testRecreateKeepsTheOpenTerminal() {
        openShell()
        val marker = stamp("recreate")
        typeInTerminal("$marker\n")
        waitTerminal(marker)

        activity!!.recreate()
        compose.waitForIdle()

        waitTerminal(marker, 15_000)
        settleTerminal()
        typeInTerminal("after-recreate\n")
        waitTerminal("after-recreate")
        assertTrue("one session after the recreate: ${textsOf(hasTestTag("session-chip"))}",
            compose.onAllNodes(hasTestTag("session-chip")).fetchSemanticsNodes().size == 1)
        back()
        assertHubLive()
    }

    // ---- rotation

    /** The remote end hears about a rotation: an SSH PTY gets a window change, wider in landscape. */
    @Test fun testRotationSendsWindowSizeToHost() {
        val port = InstrumentationRegistryArgs.port()
        val pin = InstrumentationRegistryArgs.pin()
        launch(seed(port, pin, useMosh = false))
        try {
            activity!!.onActivity { it.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT }
            openHost()
            tapCell("Shell")
            waitTerminal("donut testsshd")
            waitFor("the host never heard the portrait size", 10_000) { lastRemoteSize() != null }
            Thread.sleep(1_500) // the keyboard settles: its own window change comes first
            val portrait = lastRemoteSize()
            assertNotNull(portrait)

            activity!!.onActivity { it.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE }
            waitFor("no wider window change after rotating (portrait $portrait)", 15_000, { "; last: ${lastRemoteSize()}" }) {
                val s = lastRemoteSize() ?: return@waitFor false
                s.first > portrait!!.first && s.second < portrait.second
            }
            // The keyboard comes up again after the rotation (another, smaller window change):
            // type once the size has settled, or the resize redraw scrolls the line away.
            settle()
            typeInTerminal("landscape\n")
            waitTerminal("landscape")
            // With the keyboard up there is little room: the terminal must still have a few rows
            // (it collapsed to 0 px, one row, under the session chips and key bar).
            waitFor("fewer than 3 terminal rows in landscape with the keyboard up", 10_000, { "; had: ${terminalText()}" }) {
                (terminalText() ?: "").lines().size >= 3
            }
            assertTrue("the key bar is gone in landscape", exists(hasTestTag("keybar.compose")))

            activity!!.onActivity { it.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT }
            waitFor("no window change back to portrait's ${portrait!!.first} columns", 15_000, { "; last: ${lastRemoteSize()}" }) {
                lastRemoteSize()?.first == portrait.first
            }
        } finally {
            activity?.onActivity { it.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED }
        }
    }

    // ---- memory pressure

    /**
     * Memory pressure (iOS testMemoryWarningKeepsSessions): the system's own trim, sent with
     * `am send-trim-memory` to this process at RUNNING_CRITICAL, leaves every session alive: both
     * tabs, the same mosh screen, a live hub. The DEBUG probe (TestHooks.trimMemoryCalls) proves
     * the trim reached the activity first; without it, "nothing happened" would also pass when
     * the trim never arrived.
     */
    @Test fun testMemoryPressureKeepsSessions() {
        openHost()
        assertHubLive()
        tapCell("acme-eng-lead")
        waitTerminal("donut mosh ok")
        back()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        val marker = stamp("mem")
        settleTerminal()
        typeInTerminal("$marker\n")
        waitTerminal(marker)
        waitFor("two sessions before the trim: ${textsOf(hasTestTag("session-chip"))}", 10_000) {
            compose.onAllNodes(hasTestTag("session-chip")).fetchSemanticsNodes().size == 2
        }

        val before = TestHooks.trimMemoryCalls
        val pkg = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.content.Context>().packageName
        val said = deviceShell("am send-trim-memory $pkg RUNNING_CRITICAL")
        waitFor("the trim never reached the app (am said: \"${said.trim()}\")", 10_000) { TestHooks.trimMemoryCalls > before }
        // 15: ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL (deprecated for the system's own sends since API 34; am still sends it).
        assertEquals("the trim level", 15, TestHooks.lastTrimLevel)
        val pid = android.os.Process.myPid()
        Thread.sleep(2_000)
        assertEquals("the app died on memory pressure", pid, android.os.Process.myPid())

        waitTerminal(marker)
        settleTerminal()
        typeInTerminal("after-trim\n")
        waitTerminal("after-trim")
        assertEquals("memory pressure closed a session: ${textsOf(hasTestTag("session-chip"))}",
            2, compose.onAllNodes(hasTestTag("session-chip")).fetchSemanticsNodes().size)
        back()
        assertHubLive()
        assertHcAnswers()
    }
}

/** The default server, from the instrumentation arguments scripts/android-ui-tests.sh passes. */
object InstrumentationRegistryArgs {
    private val args get() = androidx.test.platform.app.InstrumentationRegistry.getArguments()
    fun port(): Int = args.getString("donutPort")!!.toInt()
    fun pin(): String = args.getString("donutPin")!!
}
