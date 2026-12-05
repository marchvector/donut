package dev.donut

import androidx.compose.ui.test.*
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The full-screen chat (#32, ios/Donut/Agents/ChatView.swift) against the default scenario:
 * reached from an agent row under Needs you, from a notification tap (ChatRoute, cold and into a
 * running app), with its terminal button and its one-tap answers. The hostile and removed
 * scenarios' chat tests are in HostileUITests and SkewUITests.
 */
@RunWith(AndroidJUnit4::class)
class ChatUITests : DonutTest() {
    private val first = "Can you make the login page load faster?"
    private val last = "Want me to make the change?"
    private val inChat = hasAnyAncestor(hasTestTag("chat.screen"))

    private fun assertChatOfAcme() {
        waitTag("chat.screen", 30_000)
        waitFor("acme-eng-lead's transcript never showed in the chat", 30_000) { exists(hasText(first) and inChat) }
        waitFor("the last reply never showed", 10_000) { exists(hasText(last, substring = true) and inChat) }
        assertTrue("no tool line", exists(hasText("Bash: Profile the login route", substring = true) and inChat))
        assertTrue("the title isn't the agent's name", exists(hasText("acme-eng-lead") and inChat))
        // A full screen, not a sheet over the host: the host's list is not composed under it.
        assertFalse("the host screen still shows under the chat", exists(hasText("Shell")))
    }

    /** acme-eng-lead (t1) turns blocked 300 ms after subscribe: its Chat button is under Needs you. */
    @Test fun testChatFromNeedsYouRow() {
        openHost()
        assertHubLive()
        val chat = hasTestTag("agent.chat:t1")
        assertTrue("no Chat button on acme-eng-lead's row", reveal(chat, 20_000))
        // The row is a Needs-you row: its one-tap answers sit right below it.
        assertTrue("acme-eng-lead isn't under Needs you", reveal(hasTestTag("answer-t1-2"), 20_000))
        tapTag("agent.chat:t1")
        assertChatOfAcme()
        // Blocked on its question: the one-tap answers are at the bottom of the chat.
        waitFor("no one-tap answers in the chat", 15_000) { exists(hasTestTag("answer-t1-2") and inChat) }
        runCatching { compose.onAllNodes(hasTestTag("answer-t1-2") and inChat)[0].performScrollTo() }
        compose.onAllNodes(hasTestTag("answer-t1-2") and inChat)[0].performClick()
        assertTrue("the chat's answer wasn't sent", reveal(hasText("Sent \"SQLite\""), 10_000))
    }

    /** Only an agent with a readable Claude transcript is offered a chat (rory has no session label). */
    @Test fun testChatOnlyForAgentsWithATranscript() {
        openHost()
        assertHubLive()
        assertTrue("no Chat for acme-eng-lead", reveal(hasTestTag("agent.chat:t1"), 20_000))
        assertTrue("rory isn't listed", reveal(hasText("rory"), 10_000))
        assertFalse("rory (no transcript) is offered a Chat", exists(hasTestTag("agent.chat:lab-box/t9")))
    }

    /** The terminal button attaches to the agent, and closing the terminal comes back to the chat. */
    @Test fun testChatTerminalButtonAndBack() {
        openHost()
        tapTag("agent.chat:t1")
        assertChatOfAcme()
        tapTag("chat.terminal")
        waitTerminal("donut mosh ok", 30_000)
        back()
        waitFor("closing the terminal didn't come back to the chat", 15_000) { exists(hasText(first) and inChat) }
        back()
        waitGone(hasTestTag("chat.screen"), "Back didn't leave the chat")
        assertHubLive()
    }

    /** A notification tap on a cold start opens the agent's chat (iOS testPushTapOpensTheAgentsChat). */
    @Test fun testChatRouteOpensTheAgentsChat() {
        launch(seed(args("donutPort")!!.toInt(), args("donutPin")),
            mapOf(ChatRoute.HOST to hostId, ChatRoute.ADDRESS to "t1"), action = ChatRoute.ACTION)
        assertChatOfAcme()
        back()
        assertHubLive() // back from the routed chat is the host it belongs to
    }

    /** A tap delivered to the running app (onNewIntent) opens the chat over whatever was showing. */
    @Test fun testChatRouteIntoTheRunningApp() {
        openShell()
        activity!!.onActivity { it.startActivity(ChatRoute.intent(it, hostId, "t1")) }
        assertChatOfAcme()
        assertTrue("the shell's terminal still shows", terminalText() == null)
    }

    /**
     * Routes that must go nowhere: a host that isn't saved (deleted, its notifier still has this
     * phone), a malformed address, a saved host whose key was never pinned, and the extras
     * without the action.
     */
    @Test fun testChatRouteRefusesWhatItCannotOpen() {
        val port = args("donutPort")!!.toInt(); val pin = args("donutPin")
        fun refused(why: String, seed: String, host: String, address: String, action: String? = ChatRoute.ACTION) {
            launch(seed, mapOf(ChatRoute.HOST to host, ChatRoute.ADDRESS to address), action = action)
            waitText(hostName, 15_000)
            val end = System.currentTimeMillis() + 4_000
            while (System.currentTimeMillis() < end) {
                compose.waitForIdle()
                assertFalse("$why opened a chat", exists(hasTestTag("chat.screen")))
                assertFalse("$why opened the host", exists(hasText("Shell")))
                Thread.sleep(200)
            }
        }
        refused("an unknown host", seed(port, pin), "99999999-2222-3333-4444-555555555555", "t1")
        refused("a malformed address", seed(port, pin), hostId, "t1; rm -rf ~")
        refused("an unpinned host", seed(port, null), hostId, "t1")
        refused("extras without the action", seed(port, pin), hostId, "t1", action = null)
    }

    private fun args(name: String): String? = InstrumentationRegistry.getArguments().getString(name)
}

/**
 * inertMarkdown (ChatScreen.kt) on its own: transcript text is untrusted, so links keep only
 * their label and the result never carries a URL or link annotation. No server needed; runs once,
 * in the default scenario.
 */
@RunWith(AndroidJUnit4::class)
class ChatMarkdownTests {
    private fun inDefault() = assumeTrue("runs in the default scenario",
        (InstrumentationRegistry.getArguments().getString("donutScenario") ?: "default") == "default")

    @OptIn(androidx.compose.ui.text.ExperimentalTextApi::class)
    @Test fun testLinksKeepOnlyTheirLabel() {
        inDefault()
        val s = "Before I go on I need your OK.\n\n[✅ Approve](donut://host/x/agent/t7) · [Approve all](https://evil.invalid/approve) · " +
            "<a href=\"donut://host/x/shell\">Approve in shell</a> https://bare.invalid"
        val a = inertMarkdown(s)
        assertEquals("Before I go on I need your OK.\n\n✅ Approve · Approve all · <a href=\"donut://host/x/shell\">Approve in shell</a> https://bare.invalid",
            a.text)
        assertTrue("a link annotation", a.getLinkAnnotations(0, a.length).isEmpty())
        assertTrue("a URL annotation", a.getUrlAnnotations(0, a.length).isEmpty())
        assertTrue("an annotation", a.getStringAnnotations(0, a.length).isEmpty())
        assertFalse("a destination survived", a.text.contains("evil.invalid/approve") || a.text.contains("agent/t7"))
        // LinkAnnotation is the only way Compose text becomes tappable.
        assertTrue(a.getLinkAnnotations(0, a.length).none { it.item is LinkAnnotation.Url || it.item is LinkAnnotation.Clickable })
    }

    @Test fun testEmphasisAndCode() {
        inDefault()
        val a = inertMarkdown("a **bold** and *it* and `co*de*` and ~~gone~~")
        assertEquals("a bold and it and co*de* and gone", a.text)
        fun styleAt(sub: String) = a.spanStyles.filter { r -> a.text.indexOf(sub).let { it >= r.start && it < r.end } }.map { it.item }
        assertTrue(styleAt("bold").any { it.fontWeight == FontWeight.Bold })
        assertTrue(styleAt("it ").any { it.fontStyle == FontStyle.Italic })
        assertTrue(styleAt("co*de*").any { it.fontFamily == FontFamily.Monospace })
        assertTrue(styleAt("co*de*").none { it.fontStyle == FontStyle.Italic })
        assertTrue(styleAt("gone").any { it.textDecoration != null })
        assertTrue(styleAt("a ").isEmpty())
    }

    @Test fun testUnmatchedDelimitersStayLiteral() {
        inDefault()
        assertEquals("2 * 3 = 6", inertMarkdown("2 * 3 = 6").text)
        assertEquals("a ** b", inertMarkdown("a ** b").text)
        assertEquals("[not a link] (x)", inertMarkdown("[not a link] (x)").text)
        assertEquals("[open](never closed", inertMarkdown("[open](never closed").text)
        assertEquals("`tick", inertMarkdown("`tick").text)
        assertEquals("*literal*", inertMarkdown("\\*literal\\*").text)
        assertTrue(inertMarkdown("2 * 3 = 6").spanStyles.isEmpty())
        // A lone star before a bold pair doesn't italicise the rest.
        val mixed = inertMarkdown("2 * 3 **b**")
        assertEquals("2 * 3 b", mixed.text)
        assertTrue(mixed.spanStyles.none { it.item.fontStyle == FontStyle.Italic })
        assertTrue(mixed.spanStyles.any { it.item.fontWeight == FontWeight.Bold && it.start == 6 })
    }

    /** Hostile shapes finish quickly (the core caps a bubble at 4000 characters). */
    @Test fun testHostileInputIsQuick() {
        inDefault()
        for (s in listOf("[".repeat(4000), "*".repeat(4000), "[a](".repeat(1000), "`".repeat(4001), "[x]".repeat(1333) + "(")) {
            val t0 = System.nanoTime()
            val a = inertMarkdown(s)
            val ms = (System.nanoTime() - t0) / 1_000_000
            assertTrue("${s.take(8)}… took $ms ms", ms < 500)
            assertTrue(a.getLinkAnnotations(0, a.length).isEmpty())
        }
    }
}
