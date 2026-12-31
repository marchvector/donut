package dev.donut

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The Account module (#74, ios/DonutUITests/AccountUITests.swift) against testsshd's fake cswap:
 * each test runs only on its host of the account scenario, e.g.
 * `DONUT_SCENARIOS="account#ready account#none account#hostile account#switch-fails account#broken" scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class AccountUITests : DonutTest() {
    /** More → Account on a phone; on a tablet the card is in the left column and opens the sheet. */
    private fun openAccounts() {
        waitFor("no More tab and no account card", 20_000) { exists(hasTestTag("shell.tab.more")) || exists(hasTestTag("account.card")) }
        if (exists(hasTestTag("shell.tab.more"))) {
            tapTag("shell.tab.more")
            tapTag("more.account")
        } else {
            waitTag("account.label", 20_000)
            tapTag("account.card")
        }
    }

    // textsOf pads each node with the (empty) description and field text: trim for exact checks.
    private fun text(tag: String) = textsOf(hasTestTag(tag)).joinToString(" ") { it.trim() }
    private fun desc(tag: String) = compose.onAllNodes(hasTestTag(tag)).fetchSemanticsNodes()
        .flatMap { it.config.getOrNull(SemanticsProperties.ContentDescription) ?: emptyList() }
        .joinToString(" ")

    private fun makeDefault(n: Int) {
        assertTrue(reveal(hasTestTag("account.makeDefault.$n")))
        tapTag("account.makeDefault.$n")
        tapTag("account.confirmSwitch", 5_000)
    }

    @Test fun testInAccountReadyShowsTheDefaultAndSwitches() {
        openHost()
        openAccounts()
        waitTag("account.label", 20_000)
        assertTrue("the default login, account 2: ${text("account.label")}", text("account.label") == "main")
        assertTrue("nothing focused: the host's default", text("account.title").contains("CLAUDE ACCOUNT"))
        assertTrue(desc("account.meter.7d").contains("91%"))
        assertTrue("every account is listed", reveal(hasTestTag("account.row.3")))
        assertTrue("#3 needs a new sign-in", exists(hasText("relogin_required")))
        assertTrue(reveal(hasTestTag("account.default.2")))
        // t2's session is pinned to #1; tapping it puts it on the card.
        assertTrue(reveal(hasTestTag("account.session.t2")))
        tapTag("account.session.t2")
        waitTag("account.note", 5_000)
        assertTrue(text("account.note").contains("default is #2"))
        if (!exists(hasTestTag("shell.tab.more"))) tapTag("account.card") // a tablet: the sheet closed
        makeDefault(1)
        waitTag("account.default.1", 20_000)
        assertFalse(exists(hasTestTag("account.default.2")))
    }

    @Test fun testInAccountSwitchFailsSaysWhy() {
        openHost()
        openAccounts()
        makeDefault(1)
        waitTag("account.switchError", 20_000)
        assertTrue(text("account.switchError").contains("keychain is locked"))
        assertTrue("nothing changed", exists(hasTestTag("account.default.2")))
    }

    @Test fun testInAccountNoneGreysTheCard() {
        openHost()
        waitFor("no shell", 20_000) { exists(hasTestTag("shell.tab.more")) || exists(hasTestTag("shell.column.left")) }
        if (exists(hasTestTag("shell.tab.more"))) {
            tapTag("shell.tab.more")
            tapTag("more.account")
        }
        waitTag("account.unavailable", 20_000)
        waitTag("module.hint.account", 20_000)
        assertFalse(exists(hasTestTag("account.card")))
    }

    /** cswap is there but its list is an error (a locked keychain): the card says so, no account. */
    @Test fun testInAccountBrokenSaysCswapListedNothing() {
        openHost()
        waitFor("no shell", 20_000) { exists(hasTestTag("shell.tab.more")) || exists(hasTestTag("account.card")) }
        if (exists(hasTestTag("shell.tab.more"))) {
            tapTag("shell.tab.more")
            tapTag("more.account")
        }
        waitTag("account.empty", 20_000)
        assertTrue(text("account.empty"), text("account.empty").contains("didn't list"))
        assertFalse(exists(hasTestTag("account.label")))
    }

    @Test fun testInAccountHostileShowsOnlyCleanText() {
        openHost()
        openAccounts()
        waitTag("account.label", 20_000)
        val hidden = Regex("[[\\p{Cc}&&[^\\n]]\\u200B-\\u200F\\u202A-\\u202E\\u2066-\\u2069\\uFEFF]")
        for (t in textsOf(hasText("", substring = true))) {
            assertFalse("hidden characters reached the screen: $t", hidden.containsMatchIn(t.trim()))
        }
        assertTrue(reveal(hasTestTag("account.row.4")))
        assertFalse("a forged second list is ignored", exists(hasTestTag("account.row.9")))
    }
}
