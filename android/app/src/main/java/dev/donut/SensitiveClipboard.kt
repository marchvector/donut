package dev.donut

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.PersistableBundle
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.text.AnnotatedString

/**
 * Copies of terminal screens and remote files (#35): they can hold secrets, so the clip is marked
 * sensitive and Android 13+ hides its preview (the copy toast, the keyboard's clipboard strip).
 * The iOS twin keeps such copies local-only with an expiry (TerminalView.copy).
 */
object SensitiveClip {
    /** ClipDescription.EXTRA_IS_SENSITIVE (API 33); older releases read the same key. */
    const val EXTRA_IS_SENSITIVE = "android.content.extra.IS_SENSITIVE"

    fun clipData(label: String, text: CharSequence): ClipData = ClipData.newPlainText(label, text).also { mark(it) }

    /** Mark an existing clip (every item keeps its text) sensitive. */
    fun mark(clip: ClipData): ClipData {
        val extras = clip.description.extras ?: PersistableBundle()
        extras.putBoolean(EXTRA_IS_SENSITIVE, true)
        clip.description.extras = extras
        return clip
    }

    fun isSensitive(d: ClipDescription?) = d?.extras?.getBoolean(EXTRA_IS_SENSITIVE, false) == true

    fun copy(context: Context, label: String, text: CharSequence) {
        context.getSystemService(ClipboardManager::class.java).setPrimaryClip(clipData(label, text))
    }
}

/**
 * Compose's clipboard for a text field whose contents are sensitive (the file editor): Copy and
 * Cut from its selection go through [SensitiveClip], reading (Paste) is unchanged.
 */
class SensitiveClipboardManager(private val system: ClipboardManager, private val label: String) :
    androidx.compose.ui.platform.ClipboardManager {
    override fun setText(annotatedString: AnnotatedString) {
        system.setPrimaryClip(SensitiveClip.clipData(label, annotatedString.text))
    }

    override fun getText(): AnnotatedString? =
        system.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.let { AnnotatedString(it.toString()) }

    override fun hasText(): Boolean = system.primaryClipDescription?.hasMimeType("text/*") == true

    override fun getClip(): ClipEntry? = system.primaryClip?.let { ClipEntry(it) }

    override fun setClip(clipEntry: ClipEntry?) {
        if (clipEntry == null) system.clearPrimaryClip() else system.setPrimaryClip(SensitiveClip.mark(clipEntry.clipData))
    }

    override val nativeClipboard: ClipboardManager get() = system
}
