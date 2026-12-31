package dev.donut

import android.os.ParcelFileDescriptor
import androidx.compose.ui.test.hasTestTag
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Test

/**
 * The wide shell's `side_panel` setting (#75, run on a device in slice 36; the twin of iOS
 * `testInHerdrPlusSidePanelOffOpensFilesFromTheMenuOnIPad`): with Files' side panel off, its toolbar button
 * goes and the menu opens Files instead. The display is a landscape tablet (`wm size`), put back
 * afterwards.
 */
class SidePanelUITests : DonutTest() {
    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private var resized = false

    private fun sh(cmd: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(instrumentation.uiAutomation.executeShellCommand(cmd)).bufferedReader().use { it.readText() }

    private fun density(): Int =
        Regex("density: (\\d+)").findAll(sh("wm density")).lastOrNull()?.groupValues?.get(1)?.toInt() ?: 420

    @After fun resetDisplay() { if (resized) sh("wm size reset"); resized = false }

    @Test fun testInHerdrPlusSidePanelOffOpensFilesFromTheMenu() {
        val d = density()
        sh("wm size ${1280 * d / 160}x${800 * d / 160}")
        resized = true
        waitTag("pane.list")
        openHost()
        waitTag("shell.side.files", 20_000)
        tapTag("shell.menu")
        tapTag("shell.menu.modules")
        waitTag("modules.list")
        tapTag("modules.settings.files")
        tapTag("module-settings.side_panel")
        back()
        back()
        waitTag("shell.menu", 10_000)
        waitGone(hasTestTag("shell.side.files"), "Files is still a side panel")
        tapTag("shell.menu")
        tapTag("shell.menu.files")
        waitTag("files.folder", 20_000)
        assertFalse("Files opened beside the pane", exists(hasTestTag("shell.column.side")))
    }
}
