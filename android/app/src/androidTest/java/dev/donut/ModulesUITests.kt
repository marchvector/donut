package dev.donut

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The modules (#71, ios/DonutUITests/ModulesUITests.swift): the host's shell (the phone's bottom
 * bar, a tablet's columns) and Settings → Modules, against testsshd's fake capability probe.
 * `testModules…` run on the default scenario; `testInModules<Host>…` only on that host of the
 * modules scenario, e.g.
 * `DONUT_SCENARIOS="modules#full modules#bare modules#locked modules#hostile modules#partial" scripts/android-ui-tests.sh`.
 */
@RunWith(AndroidJUnit4::class)
class ModulesUITests : DonutTest() {
    /** Settings → Modules: through More on a phone, the shell's menu on a tablet. */
    private fun openModulesScreen() {
        waitFor("no More tab and no shell menu", 15_000) { exists(hasTestTag("shell.tab.more")) || exists(hasTestTag("shell.menu")) }
        if (exists(hasTestTag("shell.tab.more"))) {
            tapTag("shell.tab.more")
            tapTag("more.modules")
        } else {
            tapTag("shell.menu")
            tapTag("shell.menu.modules")
        }
        waitTag("modules.list")
    }

    private fun hint(id: String): String? = textsOf(hasTestTag("modules.hint.$id")).firstOrNull()?.trim()?.takeIf { exists(hasTestTag("modules.hint.$id")) }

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

    private fun isWideWindow(): Boolean = exists(hasTestTag("pane.detail"))

    @Test fun testModulesShellFollowsTheModulesScreen() {
        openHost()
        if (isWideWindow()) {
            // A tablet: main-plus's columns, the host screen in the left one.
            waitTag("shell.column.left")
            waitTag("shell.column.center")
            waitText("Start agent")
            return
        }
        for (t in listOf("spaces", "agents", "work", "more")) waitTag("shell.tab.$t")
        assertTrue("a host opens on Agents", compose.onNodeWithTag("shell.tab.agents").fetchSemanticsNode().config.getOrNull(SemanticsProperties.Selected) == true)
        waitText("Start agent") // Agents is the host screen
        tapTag("shell.tab.work")
        waitTag("module.placeholder.work-github")
        waitTag("module.hint.work-github", 20_000)
        waitTag("module.setup.work-github", 20_000)
        openModulesScreen()
        // Agents has its tab to itself (Spaces shares one with Tabs and Panes).
        val toggle = hasTestTag("modules.toggle.agents")
        assertTrue(reveal(toggle))
        assertEquals(ToggleableState.On, compose.onNode(toggle).fetchSemanticsNode().config[SemanticsProperties.ToggleableState])
        compose.onNode(toggle).performClick()
        assertEquals(ToggleableState.Off, compose.onNode(toggle).fetchSemanticsNode().config[SemanticsProperties.ToggleableState])
        tapTag("modules.back")
        waitTag("shell.tab.more")
        assertFalse("Agents is off: no Agents tab", exists(hasTestTag("shell.tab.agents")))
        assertTrue("the other tabs stay", exists(hasTestTag("shell.tab.spaces")))
        tapTag("shell.tab.more")
        waitTag("more.host")
    }

    @Test fun testModulesSettingsMirrorMainPlusAndReorder() {
        openHost()
        openModulesScreen()
        // Move Setup up one with the row's accessibility action: the order follows.
        val rows = { compose.onAllNodes(hasTestTagPrefix("modules.row.")).fetchSemanticsNodes().map { it.config[SemanticsProperties.TestTag].removePrefix("modules.row.") } }
        val before = rows()
        assertEquals("setup", before.last())
        val node = compose.onNodeWithTag("modules.row.setup").fetchSemanticsNode()
        val up = node.config[SemanticsActions.CustomActions].first { it.label == "Move up" }
        compose.runOnIdle { up.action() }
        compose.waitForIdle()
        val after = rows()
        assertEquals("Setup moved up one: $after", before.indexOf("setup") - 1, after.indexOf("setup"))
        // Spaces' settings are main-plus's: tabs in the list On tap / Always / Off.
        tapTag("modules.settings.spaces")
        for (v in listOf("click", "always", "off")) waitTag("module-settings.space_tabs.$v")
        tapTag("module-settings.space_tabs.always")
        assertTrue(compose.onNodeWithTag("module-settings.space_tabs.always").fetchSemanticsNode().config.getOrNull(SemanticsProperties.Selected) == true)
    }

    @Test fun testInModulesFullEveryModuleIsReady() {
        openHost()
        openModulesScreen()
        waitText("hc 0.1.23", 20_000)
        for (id in listOf("spaces", "agents", "tabs", "panes", "account", "files", "changes", "work-github", "work-jira", "setup")) {
            assertEquals("$id should be ready", "", settledHint(id, 5_000))
        }
    }

    @Test fun testInModulesBareGreysWhatTheHostLacks() {
        openHost()
        openModulesScreen()
        assertTrue(settledHint("agents").contains("hc"))
        assertTrue(exists(hasTestTag("modules.setup.agents")))
        assertTrue(settledHint("work-github").contains("GitHub CLI"))
        assertEquals("Files needs only SFTP", "", settledHint("files", 3_000))
        tapTag("modules.setup.agents")
        waitText("Action: install-hc", 5_000)
    }

    /** The Spaces module itself says why it is empty on a host without hc, with Set up. */
    @Test fun testInModulesBareSpacesSaysWhyAndOffersSetUp() {
        openHost()
        if (!isWideWindow()) tapTag("shell.tab.spaces")
        waitTag("module.setup.spaces", 20_000)
        assertTrue(exists(hasTestTag("module.hint.spaces") and hasText("hc", substring = true)))
        assertFalse("not an endless Connecting to hc…", exists(hasTestTag("herdr.empty")))
    }

    @Test fun testInModulesLockedAsksToUnlockTheKeychain() {
        openHost()
        openModulesScreen()
        assertTrue(settledHint("work-github").contains("keychain is locked"))
        assertTrue(settledHint("work-jira").contains("twg isn't signed in"))
        assertTrue(settledHint("spaces").contains("herdr-app"))
        assertEquals("", settledHint("agents", 3_000))
    }

    @Test fun testInModulesHostileShowsOnlyCleanText() {
        openHost()
        openModulesScreen()
        assertTrue(settledHint("spaces").contains("update hc"))
        assertTrue(reveal(hasTestTag("modules.fact.os")))
        val os = textsOf(hasTestTag("modules.fact.os")).joinToString()
        assertTrue("the first os value: $os", os.contains("Linux") && !os.contains("Windows"))
        val hidden = Regex("[[\\p{Cc}&&[^\\n]]\\u200B-\\u200F\\u202A-\\u202E\\u2066-\\u2069\\uFEFF]")
        for (t in textsOf(hasText("", substring = true))) {
            assertFalse("hidden characters reached the screen: $t", hidden.containsMatchIn(t.trim()))
        }
    }

    @Test fun testInModulesPartialKeepsUnreachedModulesChecking() {
        openHost()
        openModulesScreen()
        assertTrue(reveal(hasTestTag("modules.row.work-github")))
        Thread.sleep(3_000) // the probe has answered (cut short after git)
        assertTrue("cut off before gh: not known, not missing", hint("work-github")?.contains("Checking") == true)
        assertEquals("git was reached", "", settledHint("changes", 3_000))
    }
}

/** A node whose test tag starts with [prefix]. */
fun hasTestTagPrefix(prefix: String) = SemanticsMatcher("test tag starts with $prefix") { n ->
    n.config.getOrNull(SemanticsProperties.TestTag)?.startsWith(prefix) == true
}
