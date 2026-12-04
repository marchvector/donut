package dev.donut

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Enrolment QR codes (#34; ios/DonutUITests/HostileUITests.swift's QR test). The Play services
 * scanner can't be fed by a test, so the app runs with the DEBUG `DONUT_QR_PASTE=1` hook: Scan QR
 * opens a text field whose text goes through the same parse (`parse_enrolment`) and the same
 * confirmation (the host editor, nothing saved or connected until Save and a tap).
 */
@RunWith(AndroidJUnit4::class)
class EnrolmentUITests : DonutTest() {
    private val port get() = InstrumentationRegistry.getArguments().getString("donutPort")!!.toInt()
    private val pin get() = InstrumentationRegistry.getArguments().getString("donutPin")!!
    /** The name the editor proposes for [serverHost] (its first label). */
    private val enrolledName get() = serverHost.substringBefore('.')

    @Before fun pasteEntry() {
        launch(seed(port, pin), mapOf(TestHooks.QR_PASTE to "1"))
        waitText(hostName, 10_000)
    }

    private fun code(pin: String, v: String = "1", host: String = serverHost) =
        """{"kind":"herdr-mobile-enrol","v":$v,"host":"$host","port":$port,"user":"tyler","home":"/Users/tyler/","pin":"$pin"}"""

    private fun scan(text: String) {
        tapTag("hosts.scan")
        waitTag("enrol.paste", 5_000)
        compose.onNodeWithTag("enrol.paste").performTextReplacement(text)
        tapTag("enrol.read")
        waitGone(hasTestTag("enrol.paste"), "the QR text entry stayed up")
    }

    /** The refusal shown for the last scan; nothing is offered for saving. */
    private fun refusal(): String {
        waitTag("enrol.status", 5_000)
        val status = textsOf(hasTestTag("enrol.status")).joinToString(" ").trim()
        assertFalse("a refused code opened the editor: ${screen()}", exists(hasTestTag("host.save")))
        tapTag("enrol.ok")
        waitGone(hasTestTag("enrol.status"), "the refusal never closed")
        return status
    }

    private fun assertNothingSaved() =
        assertFalse("a refused or cancelled code saved a host: ${screen()}", exists(hasText(enrolledName)))

    private fun editableText(tag: String): String = compose.onNodeWithTag(tag).fetchSemanticsNode()
        .config.getOrNull(SemanticsProperties.EditableText)?.text ?: ""

    /** The host's real code: shown to confirm (pin included), saved only on Save, then it connects. */
    @Test fun testEnrolmentQrGoodCodeIsConfirmedThenConnects() {
        scan(code(pin))
        waitTag("host.save", 5_000)
        assertEquals("the pin isn't shown to compare", pin, textsOf(hasTestTag("host.pin")).joinToString("").trim())
        assertEquals(serverHost, editableText("host.host"))
        assertEquals(port.toString(), editableText("host.port"))
        assertEquals("tyler", editableText("host.user"))
        // Cancel saves nothing.
        tapCell("Cancel")
        waitGone(hasTestTag("host.save"), "Cancel left the editor up")
        assertNothingSaved()

        scan(code(pin))
        tapTag("host.save")
        waitGone(hasTestTag("host.save"), "Save left the editor up")
        waitText(enrolledName, 10_000)
        openHost(enrolledName)
        // The pin came from the code: no Trust prompt, straight to the live dashboard.
        assertHubLive(40_000)
        assertFalse("asked to trust a key the code pinned", exists(hasText("Trust and connect")))
    }

    /**
     * A malformed pin is refused outright; a well-formed pin that isn't this host's key is shown
     * for confirmation, and then the host screen and the shell refuse to connect, in words.
     */
    @Test fun testEnrolmentQrWithAWrongPinIsRefused() {
        scan(code("SHA256:short"))
        val status = refusal()
        assertTrue("status: $status", status.startsWith("Not an enrolment code") && status.contains("pin"))
        assertNothingSaved()

        val wrong = "SHA256:" + "A".repeat(43)
        assertFalse("the server's own pin is all A's", wrong == pin)
        scan(code(wrong))
        waitTag("host.save", 5_000)
        assertEquals("the pin isn't shown to compare", wrong, textsOf(hasTestTag("host.pin")).joinToString("").trim())
        tapTag("host.save")
        waitGone(hasTestTag("host.save"), "Save left the editor up")
        openHost(enrolledName)
        waitText("Host key changed", 30_000, substring = true)
        assertFalse("offered to trust the presented key", exists(hasText("Trust and connect")))
        tapCell("Shell")
        waitText("Host key changed", 30_000)
        assertTrue(exists(hasText("Not connecting", substring = true)))
        assertTrue("a terminal opened to a host whose key doesn't match", terminalText() == null)
    }

    /** A code from a newer enrolment tool says to update donut, and offers nothing to save. */
    @Test fun testEnrolmentQrNewerVersionAsksForAnUpdate() {
        scan(code(pin, v = "2"))
        val status = refusal()
        assertTrue("status: $status", status.contains("newer than the app (v2)") && status.contains("update donut"))
        assertNothingSaved()
    }

    /** Anything else (a URL, not JSON, wrong shape, too long, an extra field, a bad host) is refused. */
    @Test fun testEnrolmentQrGarbageIsRefused() {
        val cases = listOf(
            "https://evil.example/enrol",
            "",
            "{}",
            "[1,2,3]",
            code(pin).replace("\"kind\"", "\"extra\":1,\"kind\""),
            code(pin, host = "-oProxyCommand=evil"),
            code(pin).replace("/Users/tyler/", "/Users/../root"),
            code(pin).replace("\"port\":$port", "\"port\":70000"),
            code(pin).replace("\"user\":\"tyler\"", "\"user\":\"tyler;rm\""),
            "{" + "\"a\":1,".repeat(300) + "}",
        )
        for (c in cases) {
            scan(c)
            val status = refusal()
            assertTrue("${c.take(60)}: status: $status", status.startsWith("Not an enrolment code"))
        }
        assertNothingSaved()
    }
}
