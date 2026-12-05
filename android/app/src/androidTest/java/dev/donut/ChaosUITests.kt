package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Mosh over a damaged network (#19), the twin of ios/DonutUITests/ChaosUITests.swift.
 * scripts/android-ui-tests.sh serves the pseudo-scenario `chaos-<profile>` as the default
 * scenario with testsshd's `--mosh-chaos`, so the app's mosh traffic runs through a
 * tools/udp-chaos relay, e.g. `scripts/android-ui-tests.sh --scenario chaos-lossy --scenario chaos-blackout`.
 * Each test runs only on its own scenario (`testIn<Scenario>…`).
 */
@RunWith(AndroidJUnit4::class)
class ChaosUITests : DonutTest() {
    private val noContact = hasText("No contact for", substring = true)

    private fun terminalCount(word: String) = (terminalText() ?: "").split(word).size - 1

    /** 30 % loss both ways (`lossy:rate=0.3`): every line typed arrives, exactly once. */
    @Test fun testInChaosLossyTypingArrivesOnce() {
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok", 45_000)
        val words = listOf("lossy-alpha", "lossy-bravo", "lossy-charlie", "lossy-delta")
        for (w in words) {
            typeInTerminal("$w\n")
            waitTerminal(w, 30_000)
        }
        // Converged: nothing was lost, repeated or left half-drawn.
        waitFor("lines not each shown once", 10_000, { "; had: ${terminalText()}" }) { words.all { terminalCount(it) == 1 } }
        for (w in words) assertEquals("$w shown ${terminalCount(w)} times: ${terminalText()}", 1, terminalCount(w))
    }

    /**
     * 20 s of total loss starting 15 s after the mosh session starts
     * (`blackout:after=15000,for=20000`, scripts/android-ui-tests.sh): the banner appears (after
     * 6.5 s of silence, ~21.5 s), what is typed while it shows arrives once after the blackout,
     * and the banner clears. The window is long enough that typing (a focus and IME wait of up to
     * 10 s) still lands inside it.
     */
    @Test fun testInChaosBlackoutBannerAppearsClearsAndResumes() {
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        val okAt = System.currentTimeMillis()
        typeInTerminal("before-dark\n")
        waitTerminal("before-dark")
        // No banner while the network is fine: checked only while that is certain (the banner may
        // legitimately rise from ~21.5 s after the session started, which is before okAt).
        if (System.currentTimeMillis() - okAt < 14_000) assertFalse("banner while the network is fine", exists(noContact))

        waitFor("no banner during the blackout", 35_000) { exists(noContact) }
        typeInTerminal("in-the-dark\n")
        // Typed in the dark: the banner is still up, so the line waits for the network.
        assertTrue("the blackout ended before in-the-dark was typed; it didn't test typing in the dark", exists(noContact))

        waitGone(noContact, "the banner never cleared after the blackout", 30_000)
        waitTerminal("in-the-dark", 15_000)
        typeInTerminal("after-dark\n")
        waitTerminal("after-dark", 15_000)
        assertEquals("typed-in-the-dark line repeated: ${terminalText()}", 1, terminalCount("in-the-dark"))
    }
}
