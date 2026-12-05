package dev.donut

import android.content.Intent
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.*
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * `donut://` links (#30), the routes and checks of iOS's parseRoute: every route opens its screen
 * on the saved, pinned host; a link for anything else (an unknown or unpinned host, an address
 * that isn't shell-safe, another scheme or authority) opens nothing; and a link that arrives
 * while the app is locked waits behind the lock and opens after Unlock.
 */
@RunWith(AndroidJUnit4::class)
class DeepLinkUITests : DonutTest() {
    private val unpinnedId = "00000000-0000-4000-8000-000000000009"
    private val unpinnedName = "unpinned box"
    private val base get() = "donut://host/$hostId"

    /** The default host plus an unpinned one on the same server (so a link must not trust it). */
    private fun hosts(): String {
        val a = InstrumentationRegistry.getArguments()
        val port = a.getString("donutPort")!!.toInt()
        return JSONArray().put(hostJson(port = port, pin = a.getString("donutPin")))
            .put(hostJson(name = unpinnedName, port = port, pin = null, id = unpinnedId)).toString()
    }

    private fun open(link: String, extra: Map<String, String> = emptyMap()) = launch(hosts(), extra, link)

    /** The link sent explicitly to the running activity (onNewIntent). */
    private fun send(link: String) {
        activity!!.onActivity { a ->
            a.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link), a, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP))
        }
        compose.waitForIdle()
    }

    /** Every MainActivity that exists now (any stage short of destroyed). */
    private fun mainActivities(): List<MainActivity> {
        val out = mutableListOf<MainActivity>()
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val reg = ActivityLifecycleMonitorRegistry.getInstance()
            for (stage in Stage.values()) if (stage != Stage.DESTROYED) {
                reg.getActivitiesInStage(stage).filterIsInstance<MainActivity>().forEach { if (it !in out) out += it }
            }
        }
        return out
    }

    /** For [ms], none of [what] shows (a late navigation would). */
    private fun neverShows(ms: Long, vararg what: Pair<SemanticsMatcher, String>) {
        val end = System.currentTimeMillis() + ms
        while (System.currentTimeMillis() < end) {
            compose.waitForIdle()
            for ((m, why) in what) assertFalse("$why; screen: ${screen()}", exists(m))
            Thread.sleep(100)
        }
    }

    private val locked = hasText("Unlock donut") and hasClickAction()

    // ---- parsing (the same checks as iOS parseRoute), no connection needed

    @Test fun testParseRouteAcceptsEveryRouteAndRefusesTheRest() {
        val hs = listOf(Host(id = hostId, name = "a", host = "h", user = "u", pin = "SHA256:x"),
            Host(id = unpinnedId, name = "b", host = "h", user = "u", pin = null))
        fun p(s: String) = parseRoute(Uri.parse(s), hs)
        assertEquals(DeepLink(hostId, DeepLink.Dest.Host), p(base))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Host), p("$base/"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Host), p("donut://host/${hostId.uppercase()}"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Shell), p("$base/shell"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Agent("t3")), p("$base/agent/t3"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Agent("lab-box/t9")), p("$base/agent/lab-box/t9"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Files), p("$base/files"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Company), p("$base/company"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Forwards), p("$base/forwards"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Focus), p("$base/focus"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Chat("t1")), p("$base/chat/t1"))
        // As on iOS: agent/chat without an address, or an unknown screen, is the host itself.
        assertEquals(DeepLink(hostId, DeepLink.Dest.Host), p("$base/agent"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Host), p("$base/chat"))
        assertEquals(DeepLink(hostId, DeepLink.Dest.Host), p("$base/settings"))
        // Every route survives its own form (kept across a recreate).
        for (d in listOf(DeepLink.Dest.Host, DeepLink.Dest.Shell, DeepLink.Dest.Agent("lab-box/t9"), DeepLink.Dest.Files,
            DeepLink.Dest.Company, DeepLink.Dest.Forwards, DeepLink.Dest.Focus, DeepLink.Dest.Chat("t1"))) {
            assertEquals(DeepLink(hostId, d), p(DeepLink(hostId, d).toUri()))
        }
        val refused = listOf(
            "donut://host/$unpinnedId/shell",                         // saved but not pinned
            "donut://host/99999999-2222-3333-4444-555555555555/shell", // not saved
            "donut://host/1-1-1-1-1/shell",                          // UUID.fromString's lenient form
            "donut://host/not-a-uuid",
            "donut://host",
            "donut://evil/$hostId/shell",
            "https://host/$hostId/shell",
            "DONUT://host/$hostId/shell",
            "$base/agent/-rf",
            "$base/agent/t1;reboot",
            "$base/agent/t1%3Breboot",
            "$base/agent/t1%20x",
            "$base/agent/..",
            "$base/agent/.hidden",
            "$base/agent/" + "a".repeat(129),
            "$base/chat/\$(id)",
            "$base/chat/t1'x",
            "$base/chat/%2Ft1",
        )
        for (s in refused) assertNull("accepted $s", p(s))
    }

    // ---- every route opens its screen

    @Test fun testDeepLinkOpensTheHost() {
        open(base)
        assertHubLive()
        assertTrue("not on the host's screen", exists(hasText(hostName)) && exists(hasText("Shell")))
    }

    @Test fun testDeepLinkHostIdIsCaseInsensitive() {
        open("donut://host/${hostId.uppercase()}/company")
        waitText("Acme Robotics")
    }

    @Test fun testDeepLinkOpensAShell() {
        open("$base/shell")
        waitTerminal("donut mosh ok")
    }

    /** The terminal attaches to exactly the linked address (testsshd's hc names a missing one). */
    @Test fun testDeepLinkOpensTheAgentsTerminal() {
        open("$base/agent/t404")
        waitTerminal("no terminal t404")
        open("$base/agent/lab-box/t404")
        waitTerminal("no terminal lab-box/t404")
        open("$base/agent/t1")
        waitTerminal("donut mosh ok")
    }

    @Test fun testDeepLinkOpensFiles() {
        open("$base/files")
        waitText("notes.txt")
    }

    @Test fun testDeepLinkOpensCompany() {
        open("$base/company")
        waitText("Acme Robotics")
    }

    @Test fun testDeepLinkOpensForwards() {
        open("$base/forwards")
        waitTag("forward.port")
    }

    @Test fun testDeepLinkOpensFocus() {
        open("$base/focus")
        waitText("Nothing pinned", substring = true)
    }

    @Test fun testDeepLinkOpensTheAgentsChat() {
        open("$base/chat/t1")
        // The full-screen chat, as iOS's ChatRoot opens ChatView (not a peek sheet over the host).
        waitTag("chat.screen", 30_000)
        val inChat = hasAnyAncestor(hasTestTag("chat.screen"))
        waitFor("the chat isn't acme-eng-lead's", 30_000) { exists(hasText("acme-eng-lead") and inChat) }
        waitFor("acme-eng-lead's transcript never showed", 30_000) {
            exists(hasText("Can you make the login page load faster?") and inChat)
        }
    }

    /** A link to the running app replaces what is open (here a shell) with what it asks for. */
    @Test fun testDeepLinkToTheRunningAppReplacesTheOpenScreen() {
        launch(hosts())
        openShell()
        send("$base/company")
        waitText("Acme Robotics")
        assertNull("the shell is still on screen", terminalText())
    }

    /**
     * A link as another app sends it: an implicit VIEW from an activity in a task of its own, with
     * no FLAG_ACTIVITY_NEW_TASK. It reaches the running MainActivity in donut's task; no second
     * MainActivity (its own hosts, sessions and lock) starts in the sender's task.
     */
    @Test fun testDeepLinkFromAnotherTaskReachesTheRunningApp() {
        launch(hosts())
        waitText(unpinnedName, 10_000)
        var running: MainActivity? = null
        activity!!.onActivity { running = it }
        // The sender: an activity in a task of its own (another app's), not donut's.
        val sender = ActivityScenario.launch<ComponentActivity>(
            Intent(ApplicationProvider.getApplicationContext(), ComponentActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_MULTIPLE_TASK))
        try {
            var senderTask = -1
            sender.onActivity { a ->
                senderTask = a.taskId
                val view = Intent(Intent.ACTION_VIEW, Uri.parse("$base/company"))
                    .addCategory(Intent.CATEGORY_BROWSABLE).setPackage(a.packageName)
                assertEquals("the sender's intent asks for a new task", 0, view.flags and Intent.FLAG_ACTIVITY_NEW_TASK)
                a.startActivity(view)
            }
            assertTrue("the sender shares donut's task", senderTask != running!!.taskId)
            waitText("Acme Robotics")
            val all = mainActivities()
            assertEquals("a second MainActivity started: $all", listOf(running), all)
            assertTrue("the link opened outside donut's task", all.single().taskId != senderTask)
        } finally {
            sender.close()
        }
    }

    /**
     * Reopened from Recents after Back finished it, the activity gets the task's original link
     * again (FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY, no saved state): nobody tapped it, so it opens
     * and connects nothing.
     */
    @Test fun testDeepLinkNotReplayedFromRecents() {
        open("$base/shell")
        waitTerminal("donut mosh ok")
        // launch() finishes the activity first, as Back does, then starts the same intent again.
        launch(hosts(), link = "$base/shell", flags = Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)
        waitText(unpinnedName, 10_000) // the host list
        neverShows(3_000,
            hasText("Connecting…") to "the replayed link connected",
            hasText("First connection to", substring = true) to "the replayed link asked to trust a key",
            hasText("Needs you") to "the replayed link opened the host")
        assertNull("the replayed link opened a terminal", terminalText())
    }

    // ---- refused links open nothing

    @Test fun testDeepLinkRefusedOpensNothing() {
        for (link in listOf(
            "donut://host/$unpinnedId/shell",
            "donut://host/99999999-2222-3333-4444-555555555555/company",
            "$base/agent/t1;reboot",
            "$base/chat/-x",
            "donut://evil/$hostId/company",
        )) {
            open(link)
            waitText(unpinnedName, 10_000) // the host list
            neverShows(2_000,
                hasText("Connecting…") to "$link connected",
                hasText("First connection to", substring = true) to "$link asked to trust a key",
                hasText("Acme Robotics") to "$link opened Company",
                hasText("Needs you") to "$link opened a host")
            assertNull("$link opened a terminal", terminalText())
        }
    }

    // ---- the lock

    @Test fun testDeepLinkAtLaunchWaitsForUnlock() {
        open("$base/company", mapOf(TestHooks.MANUAL_LOCK to "1"))
        waitFor("not locked", 10_000) { exists(locked) }
        neverShows(3_000, hasText("Acme Robotics") to "Company opened behind the lock",
            hasText(unpinnedName) to "the host list showed behind the lock")
        compose.onNode(locked).performClick()
        waitText("Acme Robotics")
    }

    @Test fun testDeepLinkToTheLockedRunningAppWaitsForUnlock() {
        launch(hosts(), mapOf(TestHooks.MANUAL_LOCK to "1"))
        waitFor("not locked", 10_000) { exists(locked) }
        send("$base/chat/t1")
        neverShows(3_000, hasTestTag("chat.screen") to "the chat opened behind the lock",
            hasText("Needs you") to "the host opened behind the lock")
        assertTrue("unlocked by the link", exists(locked))
        compose.onNode(locked).performClick()
        waitTag("chat.screen", 30_000)
        waitText("Can you make the login page load faster?")
    }

    /** A link held behind the lock outlives a recreate, and opens once (not again on the next). */
    @Test fun testDeepLinkHeldAcrossARecreate() {
        open("$base/company", mapOf(TestHooks.MANUAL_LOCK to "1"))
        waitFor("not locked", 10_000) { exists(locked) }
        activity!!.recreate()
        compose.waitForIdle()
        waitFor("not locked after the recreate", 10_000) { exists(locked) }
        assertFalse("Company opened behind the lock", exists(hasText("Acme Robotics")))
        compose.onNode(locked).performClick()
        waitText("Acme Robotics")
        // Opened: a second recreate must not replay the launch link (its intent is still the
        // activity's intent, and nothing is held any more).
        activity!!.recreate()
        compose.waitForIdle()
        waitFor("locked again after the second recreate", 10_000) { exists(locked) }
        compose.onNode(locked).performClick()
        waitText(hostName, 10_000)
        neverShows(3_000, hasText("Acme Robotics") to "the link opened a second time")
    }
}
