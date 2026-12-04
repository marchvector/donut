package dev.donut

import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.StrictMode
import android.provider.MediaStore
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.ByteArrayOutputStream
import java.io.IOException
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.donut_ffi.HostTarget
import uniffi.donut_ffi.SshSession

/** A real PNG in MediaStore (a content:// URI another app would share), deleted after the test. */
internal fun insertImage(ctx: Context, name: String, side: Int = 8, seed: Int = 7): Uri {
    assumeTrue("MediaStore RELATIVE_PATH needs API 29", Build.VERSION.SDK_INT >= 29)
    val bmp = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
    for (x in 0 until side) for (y in 0 until side) bmp.setPixel(x, y, android.graphics.Color.rgb((x * 37 + seed) % 256, (y * 53 + seed) % 256, (x * y + seed) % 256))
    val png = ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
    val values = ContentValues().apply {
        put(MediaStore.Images.Media.DISPLAY_NAME, name)
        put(MediaStore.Images.Media.MIME_TYPE, "image/png")
        // A folder of its own each time: a row an earlier install left behind (no longer this
        // app's to delete) otherwise made the same path a UNIQUE conflict on every later run.
        put(MediaStore.Images.Media.RELATIVE_PATH, "Pictures/donut-test-${System.nanoTime()}")
    }
    val uri = ctx.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values) ?: error("MediaStore refused the image")
    ctx.contentResolver.openOutputStream(uri)!!.use { it.write(png) }
    return uri
}

/**
 * The share target (#36) against testsshd: what another app shares reaches an agent through the
 * real ShareActivity, launched with the ACTION_SEND intents a share sheet sends.
 */
class ShareUITests : DonutTest() {
    private val ctx: Context get() = ApplicationProvider.getApplicationContext()
    private var seedJson: String? = null
    private var share: ActivityScenario<ShareActivity>? = null
    private val images = mutableListOf<Uri>()
    private val port get() = InstrumentationRegistry.getArguments().getString("donutPort")!!.toInt()
    private val pin get() = InstrumentationRegistry.getArguments().getString("donutPin")!!

    /** No MainActivity: each test opens the share sheet itself. */
    override fun start(seed: String) { seedJson = seed }

    @After fun closeShare() {
        share?.close(); share = null
        images.forEach { runCatching { ctx.contentResolver.delete(it, null, null) } }
    }

    private fun shareIntent(type: String, text: String? = null, stream: Uri? = null, lock: Boolean = false) =
        Intent(ctx, ShareActivity::class.java).setAction(Intent.ACTION_SEND).setType(type).apply {
            text?.let { putExtra(Intent.EXTRA_TEXT, it) }
            stream?.let { putExtra(Intent.EXTRA_STREAM, it) }
            putExtra(TestHooks.SEED_HOSTS, seedJson)
            if (lock) putExtra(TestHooks.TEST_LOCKED, "1") else putExtra(TestHooks.NO_LOCK, "1")
        }

    private fun launchShare(intent: Intent) { share = ActivityScenario.launch(intent) }

    private fun pick(agent: String) {
        tapTag("share.host:$hostName")
        tapTag("share.agent:$agent", 30_000)
    }

    private fun composed(): String = textsOf(hasTestTag("share.text")).joinToString(" ")

    /** Exactly what is in the compose field (no placeholder or byte counter). */
    private fun draftText(): String = compose.onAllNodes(hasTestTag("share.text")).fetchSemanticsNodes()
        .firstNotNullOfOrNull { it.config.getOrNull(SemanticsProperties.EditableText)?.text } ?: ""

    /**
     * Send, and confirm it went. acme-eng-lead turns blocked 300 ms after the hub subscribes (the
     * default scenario's timeline), and hc refuses a send to a blocked agent unless forced: then
     * the app must ask ("Send anyway?", nothing sent yet) and the forced send goes through.
     */
    private fun sendAndConfirm(agent: String) {
        tapTag("share.send")
        waitFor("never sent to $agent, nor asked to send anyway", 15_000) {
            exists(hasTestTag("share.sent")) || exists(hasTestTag("share.force"))
        }
        if (exists(hasTestTag("share.force"))) {
            assertFalse("sent before it was confirmed", exists(hasTestTag("share.sent")))
            tapTag("share.force")
        }
        waitFor("never sent to $agent", 15_000) { exists(hasTestTag("share.sent") and hasText("Sent to $agent")) }
    }

    @Test fun testShareTextGoesToComposeAndSends() {
        val text = "Please look at https://example.com/issues/42"
        launchShare(shareIntent("text/plain", text = text))
        waitFor("summary isn't Text", 10_000) { exists(hasTestTag("share.summary") and hasText("Text")) }
        pick("acme-eng-lead")
        waitTag("share.text")
        assertTrue("the shared text isn't in the compose field: ${composed()}", composed().contains(text))
        // The compose field is editable before sending.
        compose.onNodeWithTag("share.text").performTextInput("Thanks. ")
        assertTrue("typing didn't reach the draft", composed().contains("Thanks. "))
        sendAndConfirm("acme-eng-lead")
        tapTag("share.done")
        waitFor("the share sheet didn't close", 10_000) { share!!.state == androidx.lifecycle.Lifecycle.State.DESTROYED }
    }

    @Test fun testShareToBlockedAgentAsksBeforeSending() {
        launchShare(shareIntent("text/plain", text = "use the staging db"))
        pick("rory")
        waitTag("share.text")
        tapTag("share.send")
        // testsshd's hc refuses a send to a blocked agent unless forced: the app asks first.
        waitText("Send anyway?", 15_000)
        assertFalse("sent before it was confirmed", exists(hasTestTag("share.sent")))
        tapTag("share.force")
        waitFor("the forced send wasn't sent", 15_000) { exists(hasText("Sent to rory")) }
    }

    @Test fun testShareImageUploadsBySftpAndSendsItsPath() {
        val uri = insertImage(ctx, "donut share test.png").also { images += it }
        val want = ctx.contentResolver.openInputStream(uri)!!.use { it.readBytes() }
        launchShare(shareIntent("image/png", text = "What's wrong in this screenshot?", stream = uri))
        waitFor("summary doesn't count the image", 10_000) { exists(hasTestTag("share.summary") and hasText("Text · 1 image")) }
        pick("acme-eng-lead")
        waitFor("the image never uploaded", 30_000) { composed().contains("1-donut_share_test.png") }
        val path = Regex("""/\S*/\.cache/donut-share/\d{8}-\d{6}-[0-9a-f]{8}/1-donut_share_test\.png""").find(composed())?.value
            ?: error("no upload path in the draft: ${composed()}")
        assertTrue("the text was lost: ${composed()}", composed().contains("What's wrong in this screenshot?"))
        // The bytes on the host are the shared image's, read back over our own SFTP connection.
        val got = runBlocking {
            val ssh = SshSession.connect(HostTarget(serverHost, port.toUShort(), "tyler", pin), KeystoreSigner.loadOrCreate())
            try { ssh.openFiles().read(path) } finally { ssh.disconnect() }
        }
        assertArrayEquals("the uploaded file isn't the shared image", want, got)
        sendAndConfirm("acme-eng-lead")
    }

    @Test fun testShareFullTextPlusImageStillSends() {
        // 8 KiB of text is all one message carries; the image's path has to fit as well.
        val uri = insertImage(ctx, "full.png").also { images += it }
        val head = "START of a long log."
        val text = head + "x".repeat(SharePayload.MAX_TEXT_BYTES - head.length - 4) + " END"
        assertEquals(SharePayload.MAX_TEXT_BYTES, text.toByteArray().size)
        launchShare(shareIntent("image/png", text = text, stream = uri))
        waitFor("summary doesn't count the image", 10_000) { exists(hasTestTag("share.summary") and hasText("Text · 1 image")) }
        pick("acme-eng-lead")
        waitFor("the image never uploaded", 30_000) { draftText().contains("1-full.png") }
        val d = draftText()
        val path = Regex("""/\S*/\.cache/donut-share/\d{8}-\d{6}-[0-9a-f]{8}/1-full\.png$""").find(d)?.value
            ?: error("the image's path isn't whole at the end of the draft: ${d.takeLast(200)}")
        assertTrue("the draft is over what hc takes: ${d.toByteArray().size}", d.toByteArray().size <= SharePayload.MAX_TEXT_BYTES)
        assertTrue("the text's start was lost", d.startsWith(head))
        assertFalse("the text wasn't cut to make room for the path", d.contains(" END"))
        assertTrue("the path isn't on its own line", d.contains("x\n$path"))
        assertTrue("the cut isn't said", exists(hasTestTag("share.cut")))
        assertTrue("no byte counter", exists(hasTestTag("share.bytes") and hasText("${d.toByteArray().size} / ${SharePayload.MAX_TEXT_BYTES} bytes")))
        // Typing past the limit is held back, so the draft stays sendable.
        val room = SharePayload.MAX_TEXT_BYTES - d.toByteArray().size
        compose.onNodeWithTag("share.text").performTextInput("y".repeat(room + 1))
        compose.waitForIdle()
        assertEquals("an edit past the limit got in", d, draftText())
        sendAndConfirm("acme-eng-lead")
    }

    @Test fun testShareRefusesFileUrisToPrivateFiles() {
        // A hostile app shares donut's own preferences (saved hosts) as an "image".
        val prefs = Uri.parse("file://${ctx.applicationInfo.dataDir}/shared_prefs/donut.xml")
        val old = StrictMode.getVmPolicy()
        StrictMode.setVmPolicy(StrictMode.VmPolicy.Builder().build()) // let the test send a file:// URI
        try { launchShare(shareIntent("image/png", text = "harmless words", stream = prefs)) } finally { StrictMode.setVmPolicy(old) }
        waitFor("the file:// URI wasn't refused", 10_000) { exists(hasTestTag("share.summary") and hasText("Text · 1 refused")) }
        pick("acme-eng-lead")
        waitTag("share.text")
        waitFor("draft isn't just the text: ${draftText()}", 10_000) { draftText().trim() == "harmless words" }
        assertFalse("an upload started for a refused URI", exists(hasTestTag("share.progress")))
    }

    @Test fun testShareRespectsAppLock() {
        launchShare(shareIntent("text/plain", text = "secret plan", lock = true))
        waitTag("share.unlock")
        // Held for 3 s, checked throughout: no host, no shared text, no picker behind the lock.
        val end = System.currentTimeMillis() + 3_000
        while (System.currentTimeMillis() < end) {
            compose.waitForIdle()
            assertFalse("a host showed while locked", exists(hasText(hostName)))
            assertFalse("the shared text showed while locked", exists(hasText("secret plan", substring = true)))
            assertFalse("the share screen showed while locked", exists(hasTestTag("share.summary")))
            assertTrue("the lock went away", exists(hasTestTag("share.unlock")))
            Thread.sleep(200)
        }
    }
}

/** SharePayload's limits, on the device (real Intents, MediaStore and package manager); no server. */
@RunWith(AndroidJUnit4::class)
class SharePayloadTests {
    private val ctx: Context get() = ApplicationProvider.getApplicationContext()

    @Test fun capUtf8NeverSplitsACharacter() {
        assertEquals("abc", SharePayload.capUtf8("abc", 3))
        assertEquals("ab", SharePayload.capUtf8("abc", 2))
        assertEquals("a", SharePayload.capUtf8("aé", 2)) // é is 2 bytes
        assertEquals("aé", SharePayload.capUtf8("aé", 3))
        assertEquals("", SharePayload.capUtf8("😀", 3)) // an emoji is 4 bytes, one code point
        val big = "x".repeat(100_000)
        val p = SharePayload.from(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, big), ctx)
        assertEquals(SharePayload.MAX_TEXT_BYTES, p.text.length)
        assertTrue(p.trimmed)
    }

    @Test fun imagesAreCappedAndNamedSafely() {
        val uris = ArrayList((1..12).map { Uri.parse("content://dev.donut.test.nobody/img/$it") })
        val p = SharePayload.from(Intent(Intent.ACTION_SEND_MULTIPLE).setType("image/png")
            .putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris), ctx)
        assertEquals(SharePayload.MAX_IMAGES, p.images.size)
        assertEquals(2, p.refused)
        assertEquals("1-image.png", p.images[0].name)
        assertEquals("10-image.png", p.images[9].name)
        assertEquals("10 images · 2 refused", p.summary)
    }

    @Test fun nonImagesFileUrisAndOwnProvidersAreRefused() {
        val file = Uri.parse("file://${ctx.applicationInfo.dataDir}/shared_prefs/donut.xml")
        assertEquals(null, SharePayload.acceptable(ctx, file, "image/png"))
        // Another app's stream that says it's text, not an image.
        assertEquals(null, SharePayload.acceptable(ctx, Uri.parse("content://dev.donut.test.nobody/x"), "text/plain"))
        // Every provider donut itself has (same uid: readable) is refused, whatever it claims.
        @Suppress("DEPRECATION")
        val own = ctx.packageManager.getPackageInfo(ctx.packageName, android.content.pm.PackageManager.GET_PROVIDERS)
            .providers.orEmpty().flatMap { it.authority.split(';') }
        assumeTrue("donut has no content provider of its own", own.isNotEmpty())
        for (a in own) assertEquals("own provider $a", null, SharePayload.acceptable(ctx, Uri.parse("content://$a/x.png"), "image/png"))
    }

    @Test fun readBoundedRefusesPastTheLimit() {
        val uri = insertImage(ctx, "bounded.png", side = 64, seed = 3)
        try {
            val all = SharePayload.readBounded(ctx.contentResolver, uri)
            assertTrue(all.size > 100)
            try { SharePayload.readBounded(ctx.contentResolver, uri, max = 100); fail("read past the limit") } catch (_: IOException) {}
            assertArrayEquals(all, SharePayload.readBounded(ctx.contentResolver, uri, max = all.size.toLong()))
        } finally { ctx.contentResolver.delete(uri, null, null) }
    }

    @Test fun draftPutsPathsOnTheirOwnLines() {
        assertEquals("look\n/h/a.png\n/h/b.png", SharePayload.draft("  look \n", listOf("/h/a.png", "/h/b.png")))
        assertEquals("/h/a.png", SharePayload.draft("   ", listOf("/h/a.png")))
        assertEquals("hi", SharePayload.draft("hi", emptyList()))
    }

    @Test fun composeMakesRoomForThePaths() {
        val max = SharePayload.MAX_TEXT_BYTES
        val paths = listOf("/home/t/.cache/donut-share/20261204-101010-0a1b2c3d/1-a.png", "/home/t/.cache/donut-share/20261204-101010-0a1b2c3d/2-b.png")
        val full = "y".repeat(max)
        val d = SharePayload.compose(full, paths)
        assertEquals(max, SharePayload.utf8Len(d.text)) // exactly full: text, newline, paths
        assertTrue(d.cut)
        assertTrue(d.text.endsWith("y\n" + paths.joinToString("\n")))
        // Multi-byte text is cut on a character, never inside one.
        val wide = SharePayload.compose("\u00e9".repeat(max / 2), paths.take(1))
        assertTrue(SharePayload.utf8Len(wide.text) <= max)
        assertTrue(wide.text.substringBefore("\n").all { it == '\u00e9' })
        // Text that fits is left whole.
        val small = SharePayload.compose("look", paths)
        assertFalse(small.cut)
        assertEquals("look\n" + paths.joinToString("\n"), small.text)
        assertEquals(max, SharePayload.compose(full, emptyList()).text.length)
        assertFalse(SharePayload.compose(full, emptyList()).cut)
        // utf8Len counts as hc does.
        assertEquals(1 + 2 + 3 + 4, SharePayload.utf8Len("a\u00e9\u20ac\uD83D\uDE00"))
    }
}
