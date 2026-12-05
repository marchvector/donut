package dev.donut

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.compose.ui.text.TextRange
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Copies from a terminal screen or a remote file can hold secrets (#35): the clip carries
 * ClipDescription.EXTRA_IS_SENSITIVE, so Android 13+ shows no preview of it. Each test first puts
 * an unmarked sentinel on the clipboard, so a copy that never happened can't pass.
 */
@OptIn(ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class SensitiveCopyUITests : DonutTest() {
    private val clipboard: ClipboardManager get() =
        ApplicationProvider.getApplicationContext<android.content.Context>().getSystemService(ClipboardManager::class.java)

    private data class Clip(val text: String?, val description: ClipDescription?)

    private fun clip(): Clip {
        var out = Clip(null, null)
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val c = clipboard.primaryClip
            out = Clip(c?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString(), c?.description)
        }
        return out
    }

    private fun putSentinel(): String {
        val sentinel = "donut-ui-test-${System.nanoTime()}"
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            clipboard.setPrimaryClip(ClipData.newPlainText("test", sentinel))
        }
        val c = clip()
        assertEquals("couldn't set the clipboard", sentinel, c.text)
        assertFalse("a plain clip reads as sensitive (the check would pass vacuously)", SensitiveClip.isSensitive(c.description))
        return sentinel
    }

    private fun isSensitive(d: ClipDescription?) =
        d?.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE, false) == true

    @Test fun testTerminalCopyIsMarkedSensitive() {
        openShell()
        val sentinel = putSentinel()
        tapTag("key.copy")
        waitFor("the terminal's copy never reached the clipboard", 10_000, { "; clip: ${clip().text?.take(200)}" }) {
            clip().text.let { it != sentinel && it?.contains("donut mosh ok") == true }
        }
        val c = clip()
        assertTrue("the terminal copy isn't marked sensitive: ${c.description}", isSensitive(c.description))
        assertEquals(SensitiveClip.EXTRA_IS_SENSITIVE, ClipDescription.EXTRA_IS_SENSITIVE)
    }

    @Test fun testEditorCopyIsMarkedSensitive() {
        openHost()
        tapCell("Files")
        tapCell("notes.txt")
        waitTag("editor", 10_000)
        val editor = compose.onNodeWithTag("editor")
        waitFor("notes.txt never loaded", 10_000) {
            !editor.fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)?.text.isNullOrEmpty()
        }
        val text = editor.fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)!!.text
        val n = minOf(text.length, 12)
        val sentinel = putSentinel()
        editor.performClick()
        editor.performTextInputSelection(TextRange(0, n))
        editor.performSemanticsAction(SemanticsActions.CopyText)
        waitFor("the editor's copy never reached the clipboard", 10_000, { "; clip: ${clip().text?.take(200)}" }) {
            clip().text != sentinel
        }
        val c = clip()
        assertEquals("copied something other than the selection", text.substring(0, n), c.text)
        assertTrue("the editor copy isn't marked sensitive: ${c.description}", isSensitive(c.description))
        // Copying left the file alone.
        assertTrue(editor.fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)!!.text == text)
    }
}
