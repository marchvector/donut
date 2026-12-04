package dev.donut

import android.os.Process
import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The UI half of the soak (#28), the twin of ios/DonutUITests/SoakUITests.swift. Runs only
 * against the `soak` scenario: seven agents plus the Shell give eight mosh tabs, each streaming a
 * numbered line every 100 ms. For `donutSoakSeconds` (default 60: the CI-short mode of the
 * scenario matrix; `DONUT_SOAK_SECONDS=28800 scripts/android-ui-tests.sh --scenario soak` is the
 * overnight one) it keeps switching tabs, picked by `donutSoakSeed`, and checks that every tab is
 * still open, the visible tab's stream keeps rising and typing still echoes.
 */
@RunWith(AndroidJUnit4::class)
class SoakUITests : DonutTest() {
    /** The highest `soak NNNNNN` counter on the visible terminal. */
    private fun soakCounter(): Int? = (terminalText() ?: "").lines().mapNotNull { line ->
        val t = line.trim()
        if (!t.startsWith("soak ")) null else t.drop(5).takeWhile(Char::isDigit).toIntOrNull()
    }.maxOrNull()

    private fun waitSoak() = waitFor("no soak stream", 30_000, { "; had: ${terminalText()?.takeLast(300)}" }) { soakCounter() != null }

    private val chips get() = compose.onAllNodes(hasTestTag("session-chip"))
    private fun chipCount() = chips.fetchSemanticsNodes().size

    @Test fun testInSoakEightStreamingTabs() {
        val seconds = arg("donutSoakSeconds")?.toLongOrNull() ?: 60
        val rng = SplitMix64(arg("donutSoakSeed")?.toULongOrNull() ?: 1uL)
        val pid = Process.myPid()

        openHost()
        for (n in 1..7) {
            tapCell("soak-$n", 30_000)
            waitSoak()
            back()
        }
        tapCell("Shell")
        waitSoak()
        waitFor("not eight tabs: ${textsOf(hasTestTag("session-chip"))}", 20_000) { chipCount() == 8 }
        assertTrue("every chip names its host: ${textsOf(hasTestTag("session-chip"))}",
            textsOf(hasTestTag("session-chip")).all { hostName in it })

        val end = System.currentTimeMillis() + seconds * 1000
        var round = 0
        while (System.currentTimeMillis() < end) {
            round++
            val elapsed = seconds - (end - System.currentTimeMillis()) / 1000
            // The app is this process: had it crashed, the instrumentation would have died with it.
            assertEquals("the app process changed after ${elapsed}s", pid, Process.myPid())
            // Every tab stays open: one that closed mid-soak is a failure, not a smaller pool.
            assertEquals("a tab closed after ${elapsed}s: ${textsOf(hasTestTag("session-chip"))}", 8, chipCount())
            val i = (rng.next() % 8uL).toInt()
            chips[i].performScrollTo()
            chips[i].performClick()
            compose.waitForIdle()
            waitSoak()
            val before = soakCounter() ?: -1
            waitFor("tab $i stopped streaming at soak $before after ${elapsed}s", 60_000,
                { "; contact: ${if (exists(hasText("No contact", substring = true))) "lost" else "ok"}; screen ends: ${terminalText()?.takeLast(300)}" }) {
                (soakCounter() ?: -1) > before
            }
            // Every fifth round (and on the last), type into it: cat echoes the word among the stream.
            if (round % 5 == 0 || System.currentTimeMillis() + 30_000 >= end) {
                val word = "soakping$round"
                settleTerminal()
                typeInTerminal("$word\n")
                waitTerminal(word, 30_000)
            }
            // Mostly idle between rounds, as a phone on a desk is.
            Thread.sleep(minOf(30_000L, maxOf(0L, end - System.currentTimeMillis())))
        }
        assertEquals("a tab closed by the end: ${textsOf(hasTestTag("session-chip"))}", 8, chipCount())
        assertTrue("the soak never ran a round", round > 0)
        android.util.Log.i("DONUT-SOAK", "alive_at_end ${System.currentTimeMillis() / 1000} rounds=$round")
    }
}

/** A small seeded PRNG (SplitMix64, as ios/DonutUITests): the same seed replays the same choices. */
class SplitMix64(seed: ULong) {
    private var state = seed
    fun next(): ULong {
        state += 0x9E3779B97F4A7C15uL
        var z = state
        z = (z xor (z shr 30)) * 0xBF58476D1CE4E5B9uL
        z = (z xor (z shr 27)) * 0x94D049BB133111EBuL
        return z xor (z shr 31)
    }
}
