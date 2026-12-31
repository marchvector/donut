package dev.donut

import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Guided host setup (#78, ios/DonutUITests/SetupUITests.swift) against testsshd's fake setup
 * (fakes/setup.rs): every command shown before it runs, sudo confirmed twice, streamed output,
 * the device code, failures, then the re-check. Each test runs only on its host of the setup
 * scenario: `DONUT_SCENARIOS="setup#linux setup#mac setup#fail" scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class SetupUITests : DonutTest() {
    private fun openModulesScreen() {
        waitFor("no More tab and no shell menu", 15_000) { exists(hasTestTag("shell.tab.more")) || exists(hasTestTag("shell.menu")) }
        if (exists(hasTestTag("shell.tab.more"))) {
            tapTag("shell.tab.more"); tapTag("more.modules")
        } else {
            tapTag("shell.menu"); tapTag("shell.menu.modules")
        }
        waitTag("modules.list")
    }

    private fun hint(id: String): String? =
        textsOf(hasTestTag("modules.hint.$id")).firstOrNull()?.trim()?.takeIf { exists(hasTestTag("modules.hint.$id")) }

    /** The hint under a module once the probe has decided it ("" when it is ready). */
    private fun settledHint(id: String, timeoutMs: Long = 20_000): String {
        val end = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < end) {
            reveal(hasTestTag("modules.row.$id"), 2_000)
            val h = hint(id)
            if (h != null && !h.contains("Checking")) return h
            if (h == null && exists(hasTestTag("modules.row.$id"))) return ""
            Thread.sleep(300)
        }
        return hint(id) ?: ""
    }

    /** A module's Set up, from Settings → Modules. */
    private fun openSetup(module: String) {
        openModulesScreen()
        settledHint(module)
        assertTrue("no Set up for $module", reveal(hasTestTag("modules.setup.$module")))
        tapTag("modules.setup.$module")
        waitTag("setup.flow.title")
    }

    private fun command(n: Int): String = textsOf(hasTestTag("setup.step.$n.command")).joinToString()
    private fun output(): String = textsOf(hasTestTag("setup.output")).joinToString("\n")

    private fun type(tag: String, text: String) {
        assertTrue("no $tag", reveal(hasTestTag(tag)))
        compose.onNodeWithTag(tag).performTextClearance()
        compose.onNodeWithTag(tag).performTextInput(text)
    }

    /** Run, confirm (and confirm sudo when asked). */
    private fun runSetup(sudo: Boolean) {
        assertTrue(reveal(hasTestTag("setup.run")))
        tapTag("setup.run")
        waitTag("setup.confirm.commands", 5_000)
        tapTag("setup.confirm.run")
        if (sudo) {
            waitTag("setup.confirm.sudo", 5_000)
            tapTag("setup.confirm.sudo")
        } else {
            Thread.sleep(500)
            assertFalse("a second confirm without sudo", exists(hasTestTag("setup.confirm.sudo")))
        }
    }

    private fun waitResult(ok: Boolean, timeoutMs: Long = 30_000) {
        val tag = if (ok) "setup.result.ok" else "setup.result.failed"
        waitFor("no ${if (ok) "success" else "failure"}: ${output()}", timeoutMs) { exists(hasTestTag(tag)) }
        reveal(hasTestTag(tag))
    }

    @Test fun testInSetupLinuxInstallsGhWithSudoThenOffersTheLogin() {
        openHost()
        openSetup("work-github")
        assertTrue("the exact command is shown", command(0).contains("sudo -n apt-get"))
        assertTrue("marked as sudo", exists(hasTestTag("setup.step.0.sudo")))
        runSetup(sudo = true)
        waitResult(ok = true)
        assertTrue("streamed output: ${output()}", output().contains("Setting up gh"))
        assertFalse("escapes stripped", output().contains("\u001b"))
        assertTrue("the re-check found gh signed out: sign in next", reveal(hasTestTag("setup.next.gh-login")))
    }

    @Test fun testInSetupLinuxConnectsJiraWithoutKeepingTheToken() {
        openHost()
        openSetup("work-jira")
        type("setup.input.site", "example")
        type("setup.input.email", "not-an-email")
        type("setup.input.token", "ATATT3xFfGF0abc")
        assertFalse("the token is hidden", textsOf(hasTestTag("setup.input.token")).joinToString().contains("ATATT3xFfGF0abc"))
        tapTag("setup.run")
        waitTag("setup.input.email.problem", 5_000)
        assertFalse("nothing to confirm with a bad input", exists(hasTestTag("setup.confirm.run")))
        type("setup.input.email", "dev@example.com")
        assertTrue(command(0).contains("jira.env"))
        assertFalse("the token is never in the command", command(0).contains("ATATT3xFfGF0abc"))
        runSetup(sudo = false)
        waitResult(ok = true)
        val token = compose.onNodeWithTag("setup.input.token").fetchSemanticsNode().config
            .getOrElseNullable(androidx.compose.ui.semantics.SemanticsProperties.EditableText) { null }?.text ?: ""
        assertEquals("the token is dropped once it has run", "", token)
        tapTag("sub.back")
        assertEquals("Jira is ready after the re-check", "", settledHint("work-jira", 10_000))
    }

    @Test fun testInSetupLinuxStartsTheNotifierFromHostSetup() {
        openHost()
        waitFor("no More tab and no shell menu", 15_000) { exists(hasTestTag("shell.tab.more")) || exists(hasTestTag("shell.menu")) }
        if (exists(hasTestTag("shell.tab.more"))) {
            tapTag("shell.tab.more"); tapTag("more.setup")
        } else {
            tapTag("shell.menu"); tapTag("shell.menu.setup")
        }
        assertTrue("Host setup lists the stopped notifier", reveal(hasTestTag("setup.suggestion.start-notifier")))
        tapTag("setup.suggestion.start-notifier")
        waitTag("setup.flow.title")
        assertTrue(command(1).contains("systemctl --user"))
        type("setup.input.relay", "https://push.example.org")
        runSetup(sudo = false)
        waitResult(ok = true)
        assertTrue(output().contains("donut-notifier is running"))
    }

    @Test fun testInSetupMacSignsInWithADeviceCode() {
        openHost()
        openSetup("work-github")
        assertTrue(command(0).contains("gh auth login"))
        runSetup(sudo = false)
        waitTag("setup.devicecode", 10_000)
        assertEquals("cleaned of its escapes", "4F2A-9C1B", textsOf(hasTestTag("setup.devicecode")).joinToString().trim())
        assertTrue("with GitHub's page one tap away", exists(hasTestTag("setup.devicecode.open")))
        waitResult(ok = true)
        tapTag("sub.back")
        assertEquals("GitHub is ready after the re-check", "", settledHint("work-github", 10_000))
    }

    @Test fun testInSetupFailShowsWhyAndNeverSendsAPassword() {
        openHost()
        openSetup("changes")
        assertTrue(command(0).contains("sudo -n dnf install -y git"))
        runSetup(sudo = true)
        waitResult(ok = false)
        assertTrue(textsOf(hasTestTag("setup.result.failed")).joinToString().contains("password"))
        assertTrue("the command can be copied for the Shell", reveal(hasTestTag("setup.sudo.copy")))
        tapTag("sub.back")
        assertTrue("still missing after the re-check", settledHint("changes").contains("git"))
        // The device code expires: shown, then the failure, its bidi override stripped.
        assertTrue(reveal(hasTestTag("modules.setup.work-github")))
        tapTag("modules.setup.work-github")
        runSetup(sudo = false)
        waitTag("setup.devicecode", 10_000)
        waitResult(ok = false)
        assertTrue(output().contains("expired"))
        assertFalse(output().contains("\u202e") || output().contains("\u001b"))
    }
}
