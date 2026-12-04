package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.json.JSONArray
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Network conditions (#24), the twin of ios/DonutUITests/NetworkUITests.swift: every case either
 * connects or shows a clear message, within a bound (the core's default timeouts: 10 s DNS,
 * 10 s TCP connect, 20 s SSH handshake). The DNS and unrouted cases need no server; the others
 * need the fleet's `captive` and `slowssh` servers (`scripts/android-ui-tests.sh --fleet`).
 * The fleet's `ipv6` server listens on the Mac's ::1, which the emulator can't reach (10.0.2.2
 * is IPv4 only), so IPv6 stays an iOS test.
 */
@RunWith(AndroidJUnit4::class)
class NetworkUITests : DonutTest() {
    /** Relaunch with one saved host and open it. */
    private fun openNetworkHost(name: String, host: String, port: Int, pin: String? = null) {
        launch(JSONArray().put(hostJson(name = name, port = port, pin = pin, host = host)).toString())
        openHost(name)
    }

    /** Wait for a message containing every one of [parts], within [withinMs] of [t0]. */
    private fun expectMessage(vararg parts: String, withinMs: Long, t0: Long, what: String) {
        val m = parts.map { hasText(it, substring = true, ignoreCase = true) }.reduce { a, b -> a and b }
        waitFor("no $what message", withinMs - (System.currentTimeMillis() - t0)) { exists(m) }
        assertTrue("$what took too long", System.currentTimeMillis() - t0 < withinMs)
    }

    @Test fun testNetworkDnsFailureSaysTheNameDoesNotResolve() {
        val t0 = System.currentTimeMillis()
        openNetworkHost("dns-fail", "donut-test.invalid", 22)
        expectMessage("can't find donut-test.invalid", "doesn't resolve", withinMs = 15_000, t0 = t0, what = "DNS")
        assertTrue("a failed host offers Retry", exists(hasText("Retry")))
        // The shell says the same, under "Couldn't connect".
        tapCell("Shell")
        waitText("Couldn't connect", 15_000)
        assertTrue(exists(hasText("doesn't resolve", substring = true)))
    }

    @Test fun testNetworkUnroutedAddressSaysNoAnswerAndNamesTheVpn() {
        // TEST-NET-1 is never routed: like a tailnet address with Tailscale off.
        val t0 = System.currentTimeMillis()
        openNetworkHost("tailnet-box", "192.0.2.1", 22)
        val timedOut = hasText("no answer from 192.0.2.1", substring = true) and hasText("Tailscale", substring = true)
        val noRoute = hasText("can't reach 192.0.2.1", substring = true)
        waitFor("no clear unreachable message", 20_000) { exists(timedOut) || exists(noRoute) }
        assertTrue(System.currentTimeMillis() - t0 < 20_000)
        assertFalse("still connecting after the error", exists(hasText("Connecting…")))
    }

    @Test fun testNetworkCaptivePortalSaysSignInFirst() {
        val s = requireFleet("captive")
        val t0 = System.currentTimeMillis()
        openNetworkHost("cafe-wifi", serverHost, s.port, s.pin)
        // The portal keeps the connection open, so this is bounded by the handshake timeout.
        expectMessage("answered, but not with SSH", "sign in", withinMs = 30_000, t0 = t0, what = "captive portal")
        // Nothing the portal sent is shown.
        assertFalse(exists(hasText("Guest Wi-Fi", substring = true)))
    }

    @Test fun testNetworkThirtySecondHandshakeTimesOutClearly() {
        val s = requireFleet("slowssh")
        val t0 = System.currentTimeMillis()
        openNetworkHost("slow-host", serverHost, s.port, s.pin)
        waitText("Connecting…", 5_000)
        expectMessage("accepted the connection, but SSH didn't finish within 20 s", withinMs = 30_000, t0 = t0, what = "handshake timeout")
        assertTrue(exists(hasText("Retry")))
    }
}
