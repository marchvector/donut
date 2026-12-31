package dev.donut

import android.os.ParcelFileDescriptor
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasTestTag
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

/**
 * A tablet in portrait (slice 34, the twin of ios/DonutUITests/IPadPortraitUITests.swift): an open
 * host's modules get the whole width (no hosts list beside them), and the Work panel opens in a
 * bottom sheet instead of a column. Landscape keeps three columns. The display is resized with
 * `wm size` and put back afterwards: `DONUT_SCENARIOS=herdr-plus scripts/android-ui-tests.sh`.
 */
class TabletPortraitUITests : DonutTest() {
    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private var resized = false

    private fun sh(cmd: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(instrumentation.uiAutomation.executeShellCommand(cmd)).bufferedReader().use { it.readText() }

    private fun density(): Int =
        Regex("density: (\\d+)").findAll(sh("wm density")).lastOrNull()?.groupValues?.get(1)?.toInt() ?: 420

    private fun displayDp(w: Int, h: Int) {
        val d = density()
        sh("wm size ${w * d / 160}x${h * d / 160}")
        resized = true
    }

    @After fun resetDisplay() { if (resized) sh("wm size reset"); resized = false }

    private fun workState(): String? =
        compose.onAllNodes(hasTestTag("shell.work")).fetchSemanticsNodes().firstOrNull()?.config?.getOrNull(SemanticsProperties.StateDescription)

    @Test fun testInHerdrPlusWorkOpensAsBottomSheetOnPortraitTablet() {
        displayDp(800, 1280)
        waitTag("pane.list")
        openHost()
        waitTag("spaces.row.api", 20_000)
        waitGone(hasTestTag("pane.list"), "the hosts list still squeezes the host's columns in portrait")
        waitTag("shell.column.center")
        assertFalse("the Work column is open in portrait", exists(hasTestTag("shell.column.right")))
        waitFor("Work isn't a sheet in portrait: ${workState()}", 10_000) { workState() == "sheet" }
        tapTag("shell.work")
        waitTag("shell.work.sheet", 10_000)
        assertFalse("Work opened as a column, not a sheet", exists(hasTestTag("shell.column.right")))
        instrumentation.uiAutomation.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)
        waitGone(hasTestTag("shell.work.sheet"), "the sheet stayed up")
        assertEquals("Back closed the host as well as the sheet", true, exists(hasTestTag("shell.column.center")))
        // Landscape: the hosts list beside the host, and Work as a column again.
        displayDp(1280, 800)
        waitTag("pane.list")
        waitFor("Work isn't a column in landscape: ${workState()}", 10_000) { workState() == "column" }
        waitTag("shell.column.right")
    }
}
