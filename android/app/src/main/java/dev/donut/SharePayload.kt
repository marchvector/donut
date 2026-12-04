package dev.donut

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.content.IntentCompat
import java.io.ByteArrayOutputStream
import java.io.IOException
import uniffi.donut_ffi.shareFileName

/** One image another app shared: where to read it, and the safe name it gets on the host. */
data class SharedImage(val uri: Uri, val mime: String?, val name: String)

/**
 * What another app shared with donut (#36): text or a URL (EXTRA_TEXT), and images
 * (EXTRA_STREAM). All of it is untrusted and bounded here: the text to what one reply can carry,
 * the images to [MAX_IMAGES] content:// URIs from other apps (a file:// URI or one of donut's own
 * providers could hand over donut's private files: refused), each read up to [MAX_IMAGE_BYTES].
 */
class SharePayload(val text: String, val trimmed: Boolean, val images: List<SharedImage>, val refused: Int) {
    val isEmpty get() = text.isBlank() && images.isEmpty()

    /** "Text · 2 images · 1 refused" */
    val summary: String get() = listOfNotNull(
        if (text.isNotBlank()) "Text" else null,
        images.size.takeIf { it > 0 }?.let { if (it == 1) "1 image" else "$it images" },
        refused.takeIf { it > 0 }?.let { "$it refused" },
    ).joinToString(" · ")

    companion object {
        /** hc's terminal.send refuses more (MAX_REPLY_BYTES in donut-hc). */
        const val MAX_TEXT_BYTES = 8 * 1024
        const val MAX_IMAGES = 10
        const val MAX_IMAGE_BYTES = 20L * 1024 * 1024

        fun from(intent: Intent?, context: Context): SharePayload {
            if (intent == null || (intent.action != Intent.ACTION_SEND && intent.action != Intent.ACTION_SEND_MULTIPLE)) {
                return SharePayload("", false, emptyList(), 0)
            }
            val raw = runCatching { intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() }.getOrNull() ?: ""
            val text = capUtf8(raw, MAX_TEXT_BYTES)
            val uris: List<Uri> = runCatching {
                if (intent.action == Intent.ACTION_SEND_MULTIPLE)
                    IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java) ?: emptyList()
                else listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
            }.getOrDefault(emptyList())
            val images = mutableListOf<SharedImage>()
            var refused = 0
            for (u in uris) {
                val mime = if (images.size < MAX_IMAGES) acceptable(context, u, intent.type) else null
                if (mime == null) { refused++; continue }
                images += SharedImage(u, mime, shareFileName(displayName(context.contentResolver, u), mime, (images.size + 1).toUInt()))
            }
            return SharePayload(text, text.length < raw.length, images, refused)
        }

        /** The image's MIME type when donut may read it, else null. */
        fun acceptable(context: Context, uri: Uri, intentType: String?): String? {
            if (uri.scheme != ContentResolver.SCHEME_CONTENT) return null
            val authority = uri.authority ?: return null
            // A provider of donut's own (same uid, so readable) is never another app's image.
            val owner = runCatching { context.packageManager.resolveContentProvider(authority, 0)?.packageName }.getOrNull()
            if (owner == context.packageName) return null
            // The provider's word on the type wins; the intent's only when the provider says none.
            val mime = runCatching { context.contentResolver.getType(uri) }.getOrNull() ?: intentType
            return mime?.takeIf { it.startsWith("image/") }
        }

        private fun displayName(resolver: ContentResolver, uri: Uri): String? = runCatching {
            resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0)?.take(1024) else null
            }
        }.getOrNull()

        private fun utf8Width(cp: Int) = when { cp < 0x80 -> 1; cp < 0x800 -> 2; cp < 0x10000 -> 3; else -> 4 }

        /** [s] cut to at most [max] UTF-8 bytes, never inside a character. */
        fun capUtf8(s: String, max: Int): String {
            var bytes = 0
            var i = 0
            while (i < s.length) {
                val cp = s.codePointAt(i)
                val n = utf8Width(cp)
                if (bytes + n > max) return s.substring(0, i)
                bytes += n
                i += Character.charCount(cp)
            }
            return s
        }

        /**
         * [s]'s size in UTF-8 bytes as hc counts it (a lone surrogate as the 3-byte U+FFFD it
         * becomes). hc's clean_reply only drops or shrinks characters, so a message within this
         * count is never refused as too long.
         */
        fun utf8Len(s: String): Int {
            var bytes = 0
            var i = 0
            while (i < s.length) {
                val cp = s.codePointAt(i)
                bytes += utf8Width(cp)
                i += Character.charCount(cp)
            }
            return bytes
        }

        /** The whole stream, refused past [max] bytes (nothing bigger is held in memory). */
        fun readBounded(resolver: ContentResolver, uri: Uri, max: Long = MAX_IMAGE_BYTES): ByteArray {
            val input = resolver.openInputStream(uri) ?: throw IOException("couldn't open the shared image")
            input.use { s ->
                val out = ByteArrayOutputStream()
                val buf = ByteArray(64 * 1024)
                var total = 0L
                while (true) {
                    val n = s.read(buf)
                    if (n < 0) break
                    total += n
                    if (total > max) throw IOException("The image is bigger than ${max / (1024 * 1024)} MB.")
                    out.write(buf, 0, n)
                }
                return out.toByteArray()
            }
        }

        /** A message to send, and whether the shared text was cut to make room for the paths. */
        class Draft(val text: String, val cut: Boolean)

        /**
         * The message: the shared text, then each uploaded image's path on its own line, within
         * [max] bytes in all. The paths are what the agent needs to find the images, so they stay
         * whole and the text gives way: it is cut (never inside a character) to the bytes left.
         */
        fun compose(text: String, paths: List<String>, max: Int = MAX_TEXT_BYTES): Draft {
            val tail = paths.joinToString("\n")
            val room = max - utf8Len(tail) - (if (paths.isEmpty()) 0 else 1)
            val whole = text.trim()
            val body = capUtf8(whole, room.coerceAtLeast(0)).trimEnd()
            return Draft((listOfNotNull(body.ifEmpty { null }) + paths).joinToString("\n"), body.length < whole.length)
        }

        fun draft(text: String, paths: List<String>): String = compose(text, paths).text
    }
}
