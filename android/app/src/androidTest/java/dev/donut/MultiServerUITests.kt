package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Several hosts, each with one fault (#18): tools/testsshd/fleet.sh's standard set, started by
 * `scripts/android-ui-tests.sh --fleet`. Without a fleet these skip. Every fleet server serves
 * the default scenario (acme-eng-lead and rory blocked).
 */
@RunWith(AndroidJUnit4::class)
class MultiServerUITests : DonutTest() {
    /** Relaunch with exactly these saved hosts (name to fleet server; null pin = not pinned yet). */
    private fun relaunchWith(vararg hosts: Triple<String, Server, Boolean>) {
        val arr = JSONArray()
        hosts.forEachIndexed { i, (name, s, pinned) ->
            arr.put(hostJson(name = name, port = s.port, pin = if (pinned) s.pin else null, id = "00000000-0000-4000-8000-00000000000$i"))
        }
        launch(arr.toString())
    }

    /** Add a host by hand, trust its key on first connect, rename it, delete it; all saved. */
    @Test fun testFleetAddEditDeleteHost() {
        val second = requireFleet("second")
        tapTag("hosts.add")
        waitTag("host.name", 5_000)
        compose.onNodeWithTag("host.name").performTextInput("second box")
        compose.onNodeWithTag("host.host").performTextInput(serverHost)
        compose.onNodeWithTag("host.port").performTextReplacement("${second.port}")
        compose.onNodeWithTag("host.user").performTextInput("tyler")
        compose.onNodeWithTag("host.save").performClick()
        waitText("second box", 5_000)
        waitText("tyler@$serverHost:${second.port}", 5_000)

        // First connection: the fingerprint to compare, then trust → live.
        openHost("second box")
        waitText("First connection to $serverHost", 30_000, substring = true)
        assertTrue("the presented key isn't shown", exists(hasText(second.presented!!)))
        tapCell("Trust and connect")
        waitText("Needs you", 30_000)
        back()

        // Renamed; the trusted pin stays (it reconnects with no question).
        tapTag("host.edit:second box", 5_000)
        waitTag("host.name", 5_000)
        assertTrue("the editor doesn't show the pinned key", exists(hasText(second.presented!!)))
        compose.onNodeWithTag("host.name").performTextReplacement("renamed box")
        compose.onNodeWithTag("host.save").performClick()
        waitText("renamed box", 5_000)
        assertFalse(exists(hasText("second box")))
        // The add, the trusted pin and the rename reached disk (SharedPreferences writes with
        // apply(), so poll its file; the relaunch below stays in this process and its cache)...
        val prefs = java.io.File(InstrumentationRegistry.getInstrumentation().targetContext.dataDir, "shared_prefs/donut.xml")
        waitFor("the rename and pin never reached ${prefs.path}", 10_000) {
            // org.json writes "/" as "\/" (a fingerprint is base64).
            prefs.exists() && prefs.readText().replace("\\/", "/").let { "renamed box" in it && second.presented!! in it && "second box" !in it }
        }
        // ...and a relaunch with no seed lists "renamed box" and opens it with no Trust prompt.
        activity?.close(); activity = null
        launch(seed = null)
        waitText("renamed box", 10_000)
        assertFalse(exists(hasText("second box")))
        openHost("renamed box")
        waitText("Needs you", 30_000)
        assertFalse("asked to trust a pinned host again", exists(hasText("Trust and connect")))
        back()

        tapTag("host.delete:renamed box", 5_000)
        waitGone(hasText("renamed box"), "the host wasn't deleted")
        waitFor("the delete never reached ${prefs.path}", 10_000) { "renamed box" !in prefs.readText() }
        // Saved: a fresh launch (no seed) has the seeded host and not the deleted one.
        activity?.close(); activity = null
        launch(seed = null)
        waitText(hostName, 10_000)
        assertFalse("the deleted host came back", exists(hasText("renamed box")))
    }

    /** A pinned host presenting a different key: both the host screen and the shell refuse, in words. */
    @Test fun testFleetWrongHostKeyIsBlocked() {
        val s = requireFleet("keychanged")
        relaunchWith(Triple("moved box", s, true))
        openHost("moved box")
        waitText("Host key changed", 30_000, substring = true)
        assertFalse("debug text on the host screen: ${screen()}", exists(hasText("expected=", substring = true)))
        assertFalse("offered to trust the new key", exists(hasText("Trust and connect")))
        tapCell("Shell")
        waitText("Host key changed", 30_000)
        assertTrue(exists(hasText("Not connecting", substring = true)))
        assertTrue("a terminal opened to a host whose key doesn't match", terminalText() == null)
    }

    /** The host refuses the phone's key: say so and what to do, on the host screen and in the shell. */
    @Test fun testFleetRejectedKeySaysWhatToDo() {
        val s = requireFleet("rejectkeys")
        relaunchWith(Triple("strict box", s, true))
        openHost("strict box")
        waitText("refused this phone's key", 30_000, substring = true)
        assertFalse("debug text on the host screen: ${screen()}", exists(hasText("user=", substring = true)))
        assertTrue(exists(hasText("authorized_keys", substring = true)))
        tapCell("Shell")
        waitText("refused this phone's key", 30_000, substring = true)
        assertTrue(exists(hasText("Retry")))
    }

    /** No hc: the host screen says so, and the shell still works. */
    @Test fun testFleetNoHcHostStillHasAShell() {
        val s = requireFleet("nohc")
        relaunchWith(Triple("plain box", s, true))
        openHost("plain box")
        waitText("No herdr on this host", 30_000, substring = true)
        assertFalse(exists(hasText("detail=", substring = true)))
        tapCell("Shell")
        waitTerminal("donut mosh ok")
    }

    /** No mosh-server: the shell falls back to SSH, says so, and typing works. */
    @Test fun testFleetNoMoshFallsBackToSsh() {
        val s = requireFleet("nomosh")
        relaunchWith(Triple("ssh box", s, true))
        openHost("ssh box")
        tapCell("Shell")
        waitTerminal("donut testsshd")
        waitText("mosh unavailable, using SSH", 10_000, substring = true)
        assertFalse(exists(hasText("detail=", substring = true)))
        typeInTerminal("over ssh\n")
        waitTerminal("over ssh")
    }

    /** Nothing listens: a clear message and Retry, not "Connecting…" forever or an error's debug text. */
    @Test fun testFleetUnreachableHostSaysSo() {
        val s = requireFleet("unreachable")
        relaunchWith(Triple("gone box", Server(s.port, "SHA256:" + "A".repeat(43), null), true))
        openHost("gone box")
        waitText("Retry", 30_000)
        assertFalse("debug text: ${screen()}", exists(hasText("detail=", substring = true)))
        assertFalse(exists(hasText("Connecting…")))
    }

    /** The fleet view over good + nohc + keychanged + unreachable hosts: what works fills in, the rest say why. */
    @Test fun testFleetViewCombinesHostsAndNamesProblems() {
        val good = requireFleet("good"); val second = requireFleet("second")
        val nohc = requireFleet("nohc"); val changed = requireFleet("keychanged")
        relaunchWith(Triple("good box", good, true), Triple("second box", second, true),
            Triple("plain box", nohc, true), Triple("moved box", changed, true))
        tapTag("open-fleet", 10_000)
        waitFor("not 4 need you: ${textsOf(hasTestTag("fleet-needs-you-count"))}", 30_000) {
            textsOf(hasTestTag("fleet-needs-you-count")).any { it.trim().startsWith("4 need you") }
        }
        assertTrue("no No herdr for the hc-less host", reveal(hasText("No herdr", substring = true), 10_000))
        assertTrue("the key change isn't named: ${screen()}", reveal(hasText("Host key changed", substring = true), 10_000))
        assertFalse("debug text: ${screen()}", exists(hasText("expected=", substring = true) or hasText("detail=", substring = true)))
    }
}
