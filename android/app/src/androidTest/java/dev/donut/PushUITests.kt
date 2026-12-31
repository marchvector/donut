package dev.donut

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.os.Build
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.pathJoin

/**
 * Push on Android (#31), against the default scenario; the Android twin of iOS
 * PushStateUITests. FCM itself needs a Firebase project (docs/PUSH.md), so these start where the
 * app takes over: a donut-notifier data message is handed to Push.show exactly as
 * DonutMessagingService does, and the notification it posts is tapped through its own
 * PendingIntent. Registration uses a stand-in token (TestHooks.FCM_TOKEN) and is checked in the
 * host's devices.json over SFTP. The notifier's FCM side is tested in notifier/tests/fcm.rs.
 */
class PushUITests : DonutTest() {
    private val ctx: Context get() = ApplicationProvider.getApplicationContext()
    private val nm get() = ctx.getSystemService(NotificationManager::class.java)
    private val transcriptLine = "Can you make the login page load faster?"

    /** donut-notifier's FCM data for one agent (notifier/src/fcm.rs `data`). */
    private fun message(route: String = hostId, address: String = "t1", title: String = "acme-eng-lead",
                        body: String = "acme-eng-lead has a question") =
        mapOf("title" to title, "body" to body, "badge" to "2", "route" to route, "address" to address)

    private fun allowNotifications() {
        if (Build.VERSION.SDK_INT >= 33) {
            InstrumentationRegistry.getInstrumentation().uiAutomation
                .grantRuntimePermission(ctx.packageName, Manifest.permission.POST_NOTIFICATIONS)
        }
        nm.cancelAll()
    }

    private fun posted(id: Int): Notification? = nm.activeNotifications.firstOrNull { it.id == id }?.notification

    /** Post a message's notification and tap it, as the user would from the shade. */
    private fun tapNotification(data: Map<String, String>) {
        allowNotifications()
        val id = Push.show(ctx, data)
        assertNotNull("not posted: $data", id)
        var n: Notification? = null
        waitFor("notification $id never showed") { posted(id!!)?.also { n = it } != null }
        n!!.contentIntent.send()
    }

    @Test fun testNotificationTapOpensTheAgentsChat() {
        tapNotification(message())
        waitTag("chat.screen", 20_000)
        waitText(transcriptLine, 20_000)
        assertTrue("the chat is acme-eng-lead's", exists(hasText("acme-eng-lead")))
        // Back leaves the chat for the host it belongs to, which is live.
        back()
        waitGone(hasTestTag("chat.screen"), "back didn't leave the chat")
        assertHubLive()
    }

    /** A tap while another host screen is open still opens the chat (onNewIntent, not a relaunch). */
    @Test fun testNotificationTapOverAnOpenHostOpensTheChat() {
        openHost()
        assertHubLive()
        tapCell("Layouts")
        tapNotification(message())
        waitTag("chat.screen", 20_000)
        waitText(transcriptLine, 20_000)
    }

    // A second saved host on the same testsshd, so a tap can cross from one open host to another.
    private val betaId = "66666666-7777-8888-9999-000000000000"
    private val betaName = "testsshd (beta)"

    private fun launchTwoHosts() {
        val args = InstrumentationRegistry.getArguments()
        val port = requireNotNull(args.getString("donutPort")).toInt()
        val pin = args.getString("donutPin")
        launch(JSONArray().put(hostJson(port = port, pin = pin))
            .put(hostJson(name = betaName, port = port, pin = pin, id = betaId)).toString())
    }

    private val changesTitle = hasText("Changes · ", substring = true)

    /** Open acme-eng-lead's Changes (through its peek sheet) on the host that is open. */
    private fun openChanges() {
        assertHubLive()
        peek("acme-eng-lead")
        tap(hasText("Changes") and hasClickAction(), "Changes chip")
        waitFor("Changes never opened") { exists(changesTitle) }
    }

    /**
     * Changes open on one host, then a tap for another: the chat shows, on the tapped host's hub,
     * and nothing of the first host's screen comes back once the chat is left.
     */
    @Test fun testTapForAnotherHostReplacesItsOpenChanges() {
        launchTwoHosts()
        openHost(betaName)
        openChanges()
        tapNotification(message(route = hostId))
        waitTag("chat.screen", 20_000)
        waitText(transcriptLine, 20_000)
        assertFalse("the other host's Changes is still showing", exists(changesTitle))
        back()
        waitGone(hasTestTag("chat.screen"), "back didn't leave the chat")
        assertHubLive()
        assertFalse("the other host's Changes came back", exists(changesTitle))
        assertFalse("the tapped host isn't the one open", exists(hasText(betaName)))
        assertTrue("the tapped host isn't the one open", exists(hasText(hostName)))
    }

    /** A peek sheet open on one host doesn't come back over another host the tap opened. */
    @Test fun testTapForAnotherHostDropsItsPeek() {
        launchTwoHosts()
        openHost(betaName)
        assertHubLive()
        peek("acme-eng-lead")
        tapNotification(message(route = hostId))
        waitTag("chat.screen", 20_000)
        waitText(transcriptLine, 20_000)
        back()
        waitGone(hasTestTag("chat.screen"), "back didn't leave the chat")
        assertHubLive()
        assertFalse("the other host's peek sheet came back", exists(hasTestTag("peek.sheet")))
        assertTrue("the tapped host isn't the one open", exists(hasText(hostName)))
    }

    /** On the same host, an open Changes doesn't hide the chat a tap opens (nor does a second tap). */
    @Test fun testTapOverOpenChangesOnTheSameHostShowsTheChat() {
        openHost()
        openChanges()
        tapNotification(message())
        waitTag("chat.screen", 20_000)
        assertFalse("Changes still hides the chat", exists(changesTitle))
        // Changes from the chat, then a tap for that same agent again: the chat comes back.
        tapTag("chat.changes")
        waitFor("Changes never opened from the chat") { exists(changesTitle) }
        tapNotification(message())
        waitTag("chat.screen", 20_000)
        assertFalse("a second tap left Changes over the chat", exists(changesTitle))
    }

    /** The phone deleted the host, but its notifier still has the token: the tap opens nothing. */
    @Test fun testTapForADeletedHostGoesNowhere() {
        launch(seed(requireNotNull(InstrumentationRegistry.getArguments().getString("donutPort")).toInt(),
            InstrumentationRegistry.getArguments().getString("donutPin")),
            mapOf(Push.EXTRA_ROUTE to "0d5e1a52-7c3b-4e8b-9a11-2b7f3c4d5e6f", Push.EXTRA_ADDRESS to "t1"), action = Push.ACTION_TAP)
        waitText(hostName, 10_000)
        compose.waitForIdle() // the tap's LaunchedEffect has run
        assertFalse("a tap for a deleted host opened a chat", exists(hasTestTag("chat.screen")))
        assertFalse("the tap opened a host", exists(hasText("Needs you")))
        // The app is still usable: the remaining host opens.
        openHost()
        assertHubLive()
    }

    /** An address the app refuses (option-like, shell-unsafe) opens nothing, not even the host. */
    @Test fun testTapWithABadAddressGoesNowhere() {
        for (bad in listOf("-rf", "t1; rm -rf ~", "t1\n")) {
            launch(seed(requireNotNull(InstrumentationRegistry.getArguments().getString("donutPort")).toInt(),
                InstrumentationRegistry.getArguments().getString("donutPin")),
                mapOf(Push.EXTRA_ROUTE to hostId, Push.EXTRA_ADDRESS to bad), action = Push.ACTION_TAP)
            waitText(hostName, 10_000)
            compose.waitForIdle()
            assertFalse("address ${bad.trim()} opened a chat", exists(hasTestTag("chat.screen")))
            assertFalse("address ${bad.trim()} opened the host", exists(hasText("Needs you")))
        }
    }

    /** Only a saved host whose key is pinned, at a valid address, is a tap target. */
    @Test fun testPushTargetChecksHostPinAndAddress() {
        val pinned = Host(id = hostId, name = "a", host = "h", user = "u", pin = "SHA256:x")
        val unpinned = Host(id = "22222222-0000-0000-0000-000000000000", name = "b", host = "h", user = "u")
        val hosts = listOf(pinned, unpinned)
        assertEquals(hostId to "t1", Push.target(hostId, "t1", hosts))
        assertEquals(hostId to "lab-box/t9", Push.target(hostId, "lab-box/t9", hosts))
        assertNull("unpinned host", Push.target(unpinned.id, "t1", hosts))
        assertNull("unknown host", Push.target("33333333-0000-0000-0000-000000000000", "t1", hosts))
        assertNull("no route", Push.target(null, "t1", hosts))
        assertNull("no address", Push.target(hostId, null, hosts))
        assertNull("empty address", Push.target(hostId, "", hosts))
        assertNull("option-like", Push.target(hostId, "-rf", hosts))
        assertNull("shell", Push.target(hostId, "t1; rm -rf ~", hosts))
        assertNull("huge", Push.target(hostId, "t" + "1".repeat(300), hosts))
    }

    /** A host's text is cleaned for the lock screen; a message without a route or address isn't ours. */
    @Test fun testNotificationTextIsCleanedAndBounded() {
        allowNotifications()
        val id = Push.show(ctx, message(title = "web‮lead\u0007", body = "line one\nline two " + "x".repeat(500)))
        assertNotNull(id)
        var n: Notification? = null
        waitFor("notification never showed") { posted(id!!)?.also { n = it } != null }
        val title = n!!.extras.getCharSequence(Notification.EXTRA_TITLE).toString()
        val body = n!!.extras.getCharSequence(Notification.EXTRA_TEXT).toString()
        assertEquals("weblead", title)
        assertTrue(body, body.startsWith("line oneline two ") && body.length == 200)
        assertEquals(Push.CHANNEL, n!!.channelId)
        // Same host and agent: replaced, not stacked.
        assertEquals(id, Push.show(ctx, message(body = "again")))
        waitFor("not replaced") { posted(id!!)?.extras?.getCharSequence(Notification.EXTRA_TEXT)?.toString() == "again" }
        assertEquals(1, nm.activeNotifications.count { it.id == id })
        // Not one of ours.
        assertNull(Push.show(ctx, mapOf("title" to "hi", "body" to "no route")))
        assertNull(Push.show(ctx, message(route = "")))
        assertNull(Push.show(ctx, message(route = "r".repeat(65))))
    }

    /** On connect the app puts this phone in the host's devices.json: android, its env, this host's id as the route. */
    @Test fun testRegistersWithTheHostOnConnect() {
        val token = "test-fcm:APA91b_${System.currentTimeMillis()}"
        val args = InstrumentationRegistry.getArguments()
        launch(seed(requireNotNull(args.getString("donutPort")).toInt(), args.getString("donutPin")), mapOf(TestHooks.FCM_TOKEN to token))
        openHost()
        assertHubLive()
        val target = Host(id = hostId, name = hostName, host = serverHost, port = args.getString("donutPort")!!.toInt(),
            user = "tyler", pin = args.getString("donutPin")).target
        var devices = "(unread)"
        waitFor("devices.json never listed the token", 20_000, { "; devices.json: $devices" }) {
            devices = runBlocking {
                val s = SshSession.connect(target, KeystoreSigner.loadOrCreate())
                try { val f = s.openFiles(); String(f.read(pathJoin(f.home(), ".config/donut/devices.json"))) }
                finally { s.disconnect() }
            }
            devices.contains(token)
        }
        val arr = JSONArray(devices)
        val me = (0 until arr.length()).map { arr.getJSONObject(it) }.single { it.getString("token") == token }
        assertEquals("android", me.getString("platform"))
        assertEquals("debug", me.getString("env"))
        assertEquals(hostId, me.getString("route"))
        assertTrue(me.getString("label").isNotBlank())
        // A new token (Firebase rotated it) replaces the old one on the next connect.
        val newer = "$token-2"
        launch(seed(args.getString("donutPort")!!.toInt(), args.getString("donutPin")), mapOf(TestHooks.FCM_TOKEN to newer))
        openHost()
        assertHubLive()
        waitFor("the rotated token never replaced the old one", 20_000, { "; devices.json: $devices" }) {
            devices = runBlocking {
                val s = SshSession.connect(target, KeystoreSigner.loadOrCreate())
                try { val f = s.openFiles(); String(f.read(pathJoin(f.home(), ".config/donut/devices.json"))) }
                finally { s.disconnect() }
            }
            devices.contains(newer) && !devices.contains("\"$token\"")
        }
    }
}
