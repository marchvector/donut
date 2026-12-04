package dev.donut

import android.content.Context
import android.content.Intent
import android.database.Cursor
import android.net.Uri
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import uniffi.donut_ffi.HostTarget
import uniffi.donut_ffi.RemoteFiles
import uniffi.donut_ffi.SshSession
import java.io.FileNotFoundException
import java.io.IOException
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.regex.Pattern

/**
 * The Documents provider (#37) against testsshd's sandbox: the roots a file picker sees, reading
 * and saving through DocumentsContract and through the system picker (ACTION_OPEN_DOCUMENT /
 * ACTION_CREATE_DOCUMENT), the app lock, bounds and forged ids. What the provider did is checked
 * on the host over a separate SFTP connection, never through the provider itself.
 *
 * Files live in the default scenario's `.config/donut-documents/` (hello.txt, run.sh at 0751),
 * rewritten on every testsshd start; anything a test creates there it removes.
 */
class DocumentsUITests : DonutTest() {
    private val ctx: Context get() = ApplicationProvider.getApplicationContext()
    private val resolver get() = ctx.contentResolver
    private val authority get() = DonutDocumentsProvider.authority
    private val args get() = InstrumentationRegistry.getArguments()
    private val port get() = args.getString("donutPort")!!.toInt()
    private val pin get() = args.getString("donutPin")!!
    private val folder = ".config/donut-documents"
    private val hello = "hello from the donut documents provider\n"
    private val stamp = System.currentTimeMillis().toString()
    private val device by lazy { UiDevice.getInstance(InstrumentationRegistry.getInstrumentation()) }
    private val made = mutableListOf<String>()

    @Before fun unlocked() {
        // The lock is on (the default) and the app unlocked it (DONUT_NO_LOCK), so the provider is open.
        ctx.getSharedPreferences("donut", 0).edit().putBoolean(AppLock.ENABLED_KEY, true).commit()
        waitFor("the provider never opened after the app unlocked", 10_000) { DocumentsGate.isOpen(ctx) }
    }

    @After fun cleanUp() {
        DocumentsGate.unlock(ctx)
        if (made.isNotEmpty()) runCatching { sftp { f, home -> made.forEach { runCatching { f.remove("$home/$it") } } } }
    }

    // ---- helpers

    /** Work on the host directly, over a connection of its own (the provider's isn't trusted to check itself). */
    private fun <T> sftp(block: suspend (RemoteFiles, String) -> T): T = runBlocking(Dispatchers.IO) {
        val s = SshSession.connect(HostTarget(serverHost, port.toUShort(), "tyler", pin), KeystoreSigner.loadOrCreate())
        try {
            val f = s.openFiles()
            block(f, f.home().trimEnd('/'))
        } finally { s.disconnect() }
    }

    private fun docUri(id: String): Uri = DocumentsContract.buildDocumentUri(authority, id)
    private fun homeId() = DonutDocumentsProvider.documentId(hostId, DonutDocumentsProvider.HOME)

    private fun <T> Cursor?.rows(block: (Cursor) -> T): List<T> = this?.use { c ->
        val out = mutableListOf<T>()
        while (c.moveToNext()) out += block(c)
        out
    } ?: emptyList()

    private fun Cursor.str(col: String) = getString(getColumnIndexOrThrow(col))

    private fun roots(): List<Pair<String, String>> =
        resolver.query(DocumentsContract.buildRootsUri(authority), null, null, null, null)
            .rows { it.str(DocumentsContract.Root.COLUMN_ROOT_ID) to it.str(DocumentsContract.Root.COLUMN_TITLE) }

    /** (id, display name, mime) of a folder's children, or null when the provider refused. */
    private fun children(parentId: String): List<Triple<String, String, String>>? =
        resolver.query(DocumentsContract.buildChildDocumentsUri(authority, parentId), null, null, null, null)?.let { c ->
            c.rows { Triple(it.str(Document.COLUMN_DOCUMENT_ID), it.str(Document.COLUMN_DISPLAY_NAME), it.str(Document.COLUMN_MIME_TYPE)) }
        }

    private fun child(parentId: String, name: String): String {
        val kids = children(parentId) ?: fail("the provider refused to list $parentId").let { emptyList() }
        return kids.firstOrNull { it.second == name }?.first ?: fail("no $name in $parentId: ${kids.map { it.second }}").let { "" }
    }

    /** The test folder's document id, walked to from the host's root as a picker would. */
    private fun folderId(): String {
        var id = homeId()
        for (seg in folder.split('/')) id = child(id, seg)
        return id
    }

    private fun readDoc(uri: Uri) = resolver.openInputStream(uri)!!.use { it.readBytes() }

    /**
     * Write and fsync, as a careful app does: the provider saves on fsync and reports a failed
     * save there, so the host has it when this returns.
     */
    private fun writeDoc(uri: Uri, bytes: ByteArray, mode: String = "wt") =
        resolver.openFileDescriptor(uri, mode)!!.use { pfd ->
            val out = java.io.FileOutputStream(pfd.fileDescriptor)
            out.write(bytes)
            pfd.fileDescriptor.sync()
        }

    /** What most apps do: write and close, no fsync. The provider saves on release, just after. */
    private fun writeAndClose(uri: Uri, bytes: ByteArray) = resolver.openOutputStream(uri)!!.use { it.write(bytes) }

    private fun waitOnHost(rel: String, want: String) {
        var had: String? = null
        waitFor("the host never had the save in $rel", 15_000, { "; had ${had?.take(200)}" }) {
            had = runCatching { sftp { f, home -> String(f.read("$home/$rel")) } }.getOrNull()
            had == want
        }
    }

    // ---- roots

    @Test fun testDocumentsRootsArePinnedHostsOnly() {
        val unpinnedId = "99999999-2222-3333-4444-555555555555"
        launch(JSONArray().put(hostJson(port = port, pin = pin))
            .put(hostJson(name = "unpinned box", port = port, pin = null, id = unpinnedId)).toString())
        waitFor("the pinned host's root never showed", 10_000) { roots().isNotEmpty() }
        assertEquals("one root, the pinned host", listOf(hostId to hostName), roots())
        // An unpinned host's documents are refused even by id.
        assertNull(resolver.query(docUri(DonutDocumentsProvider.documentId(unpinnedId, "~")), null, null, null, null))

        launch("[]")
        waitFor("a removed host's root stayed", 10_000) { roots().isEmpty() }
    }

    // ---- reading and saving

    @Test fun testDocumentsReadAFile() {
        val id = child(folderId(), "hello.txt")
        assertEquals(hello, String(readDoc(docUri(id))))
        val (mime, size) = resolver.query(docUri(id), null, null, null, null).rows {
            it.str(Document.COLUMN_MIME_TYPE) to it.getLong(it.getColumnIndexOrThrow(Document.COLUMN_SIZE))
        }.single()
        assertEquals("text/plain", mime)
        assertEquals(hello.length.toLong(), size)
        assertEquals("the home folder is the root's document", hostName,
            resolver.query(docUri(homeId()), null, null, null, null).rows { it.str(Document.COLUMN_DISPLAY_NAME) }.single())
    }

    @Test fun testDocumentsSaveIsAtomicAndKeepsTheMode() {
        val dir = folderId()
        val id = child(dir, "run.sh")
        val body = "#!/bin/sh\necho saved by the provider $stamp\n".toByteArray()
        writeDoc(docUri(id), body)
        val (onHost, mode, leftovers) = sftp { f, home ->
            val p = "$home/$folder/run.sh"
            Triple(f.read(p), f.stat(p).mode, f.list("$home/$folder").map { it.name }.filter { ".donut-" in it })
        }
        assertArrayEquals("the host has what was written", body, onHost)
        assertEquals("the save kept run.sh's mode (0751)", "751", mode?.toString(8))
        assertTrue("no temp file left beside it: $leftovers", leftovers.isEmpty())

        // "rw" starts from the file's contents: writing over the start keeps the rest. Closed
        // without an fsync, it is saved on release.
        resolver.openFileDescriptor(docUri(id), "rw")!!.use { pfd ->
            java.io.FileOutputStream(pfd.fileDescriptor).write("#!/usr/sh".toByteArray())
        }
        waitOnHost("$folder/run.sh", "#!/usr/sh\necho saved by the provider $stamp\n")
        assertEquals("still 0751 after the second save", "751", sftp { f, home -> f.stat("$home/$folder/run.sh").mode?.toString(8) })
    }

    /**
     * A symlink the host re-points while a document is open never redirects the save: `link.txt`
     * points at `opened.txt` when the picker app opens it, then at `secret.txt` (the scenario's
     * `swap.txt`, renamed over it). The save is refused; `secret.txt` is untouched.
     */
    @Test fun testDocumentsSaveNeverFollowsARepointedSymlink() {
        val id = child(folderId(), "link.txt")
        val opened = "the file you opened\n"
        val secret = "a file you never opened: keep me\n"
        fun onHost(name: String) = sftp { f, home -> String(f.read("$home/$folder/$name")) }
        // Re-point link.txt at secret.txt (and back) with renames only: the old link steps aside.
        fun repoint() = sftp { f, home ->
            f.rename("$home/$folder/link.txt", "$home/$folder/was-link-$stamp.txt")
            f.rename("$home/$folder/swap.txt", "$home/$folder/link.txt")
        }
        fun restore() = sftp { f, home ->
            if (f.list("$home/$folder").any { it.name == "was-link-$stamp.txt" }) {
                f.rename("$home/$folder/link.txt", "$home/$folder/swap.txt")
                f.rename("$home/$folder/was-link-$stamp.txt", "$home/$folder/link.txt")
            }
            f.write("$home/$folder/opened.txt", opened.toByteArray())
        }
        fun isLink(name: String) = sftp { f, home -> f.list("$home/$folder").single { it.name == name }.isSymlink }
        assertEquals("the scenario's link", opened, onHost("link.txt"))

        for (mode in listOf("rw", "wt")) {
            try {
                resolver.openFileDescriptor(docUri(id), mode)!!.use { pfd ->
                    val out = java.io.FileOutputStream(pfd.fileDescriptor)
                    val first = "edit 1 ($mode), longer than the file you opened\n"
                    out.write(first.toByteArray())
                    pfd.fileDescriptor.sync()
                    assertEquals("$mode: saved into the file the link pointed at", first, onHost("opened.txt"))
                    assertTrue("$mode: the link is still a link", isLink("link.txt"))

                    repoint()
                    assertEquals("re-pointed on the host", secret, onHost("link.txt"))
                    out.write("edit 2 ($mode): must never land in secret.txt\n".toByteArray())
                    try {
                        pfd.fileDescriptor.sync()
                        fail("$mode: a save followed the re-pointed link")
                    } catch (e: java.io.SyncFailedException) {
                        // refused
                    }
                    assertEquals("$mode: the link's new target is untouched", secret, onHost("secret.txt"))
                    assertEquals("$mode: the opened file wasn't silently written either", first, onHost("opened.txt"))
                }
                // Closed still dirty: the save on release is refused too. Put the link back only
                // once that has had its chance, so a save that followed the link would show.
                SystemClock.sleep(2_000)
                assertEquals("$mode: nothing saved on close either", secret, onHost("secret.txt"))
                assertTrue("$mode: the re-pointed link is left alone", isLink("link.txt"))
            } finally { restore() }
        }
    }

    @Test fun testDocumentsCreateRenameDelete() {
        val dir = folderId()
        val name = "made-$stamp.txt"
        made += "$folder/$name"; made += "$folder/made-$stamp (1).txt"; made += "$folder/renamed-$stamp.txt"; made += "$folder/sub-$stamp"
        val uri = DocumentsContract.createDocument(resolver, docUri(dir), "text/plain", name)
        assertNotNull("createDocument refused", uri)
        writeDoc(uri!!, "made by a picker\n".toByteArray())
        assertEquals("made by a picker\n", sftp { f, home -> String(f.read("$home/$folder/$name")) })

        // The same name again: a second file beside it, never the first one replaced.
        val again = DocumentsContract.createDocument(resolver, docUri(dir), "text/plain", name)
        assertEquals("made-$stamp (1).txt", resolver.query(again!!, null, null, null, null).rows { it.str(Document.COLUMN_DISPLAY_NAME) }.single())
        assertEquals("made by a picker\n", sftp { f, home -> String(f.read("$home/$folder/$name")) })

        val renamed = DocumentsContract.renameDocument(resolver, uri, "renamed-$stamp.txt")
        assertNotNull("rename refused", renamed)
        val names = sftp { f, home -> f.list("$home/$folder").map { it.name } }
        assertTrue("renamed on the host: $names", "renamed-$stamp.txt" in names && name !in names)
        assertEquals("made by a picker\n", String(readDoc(renamed!!)))
        // Renaming onto a file that exists is refused, and nothing moves.
        // (DocumentsContract rethrows the provider's refusal to an app targeting O and up; older ones get null.)
        val onto = runCatching { DocumentsContract.renameDocument(resolver, again, "renamed-$stamp.txt") }
        assertTrue("a rename onto an existing file wasn't refused: $onto", onto.isFailure || onto.getOrNull() == null)
        onto.exceptionOrNull()?.let { assertTrue("refused for another reason: $it", "already exists" in (it.message ?: "")) }
        assertTrue(sftp { f, home -> f.list("$home/$folder").any { it.name == "made-$stamp (1).txt" } })

        val sub = DocumentsContract.createDocument(resolver, docUri(dir), Document.MIME_TYPE_DIR, "sub-$stamp")
        assertTrue("a folder was made", sftp { f, home -> f.stat("$home/$folder/sub-$stamp").isDir })

        assertTrue(DocumentsContract.deleteDocument(resolver, renamed))
        assertTrue(DocumentsContract.deleteDocument(resolver, again))
        assertTrue(DocumentsContract.deleteDocument(resolver, sub!!))
        val left = sftp { f, home -> f.list("$home/$folder").map { it.name } }
        assertTrue("deleted on the host: $left", left.none { stamp in it })
        assertTrue("the listing follows", children(dir)!!.none { stamp in it.second })
    }

    // ---- bounds and hostile input

    @Test fun testDocumentsReadsAndWritesAreBounded() {
        val big = "big-$stamp.bin"
        made += "$folder/$big"
        sftp { f, home -> f.write("$home/$folder/$big", ByteArray(DonutDocumentsProvider.MAX_BYTES + 1)) }
        val bigId = child(folderId(), big)
        try {
            resolver.openFileDescriptor(docUri(bigId), "r")!!.close()
            fail("a file over the limit was opened")
        } catch (e: FileNotFoundException) {
            // refused
        }

        val name = "toobig-$stamp.bin"
        made += "$folder/$name"
        val uri = DocumentsContract.createDocument(resolver, docUri(folderId()), "application/octet-stream", name)!!
        try {
            writeDoc(uri, ByteArray(DonutDocumentsProvider.MAX_BYTES + 1) { 7 })
            fail("writing past the limit went through")
        } catch (e: IOException) {
            // refused
        }
        // Nothing half-written was saved: the new file is still empty.
        SystemClock.sleep(1_000)
        assertEquals(0UL, sftp { f, home -> f.stat("$home/$folder/$name").size })
    }

    @Test fun testDocumentsHostileNamesAndForgedIds() {
        val weird = "bad\nname‮txt.exe"
        made += "$folder/$weird"
        sftp { f, home -> f.write("$home/$folder/$weird", "x".toByteArray()) }
        val names = children(folderId())!!.map { it.second }
        assertTrue("a newline or bidi override is shown escaped: $names", "bad\\nname\\u{202E}txt.exe" in names)
        assertTrue(names.none { '\n' in it || '‮' in it })

        for (forged in listOf("$hostId:/etc/../etc/passwd", "$hostId:relative/path", "$hostId:/a//b", "$hostId:/a/",
                "nohost:~", "$hostId", ":~", "$hostId:/x\u0000y")) {
            assertNull("forged id $forged was served", resolver.query(docUri(forged), null, null, null, null))
        }
        val dir = docUri(folderId())
        for (bad in listOf("../escape-$stamp", "a/b-$stamp", "..", ".", "nl\n$stamp")) {
            assertNull("created \"$bad\"", runCatching { DocumentsContract.createDocument(resolver, dir, "text/plain", bad) }.getOrNull())
        }
        val home = sftp { f, h -> f.list(h).map { it.name } + f.list("$h/.config").map { it.name } }
        assertTrue("nothing escaped the folder: $home", home.none { stamp in it })
    }

    // ---- the app lock

    @Test fun testDocumentsRefusedWhileLocked() {
        val id = child(folderId(), "hello.txt")
        val open = resolver.openFileDescriptor(docUri(id), "r")!!
        try {
            DocumentsGate.lock(ctx)
            assertTrue("roots while locked: ${roots()}", roots().isEmpty())
            assertNull("listed while locked", children(homeId()))
            assertNull("a document while locked", resolver.query(docUri(id), null, null, null, null))
            try {
                resolver.openFileDescriptor(docUri(id), "r")!!.close()
                fail("opened while locked")
            } catch (e: FileNotFoundException) {
                assertTrue("says why: ${e.message}", e.message!!.contains("locked"))
            }
            try {
                android.os.ParcelFileDescriptor.AutoCloseInputStream(open.dup()).use { it.readBytes() }
                fail("a file opened before the lock still read after it")
            } catch (e: IOException) {
                // refused
            }
        } finally { open.close() }

        DocumentsGate.unlock(ctx)
        assertEquals(hello, String(readDoc(docUri(id))))

        // In the background within the app's grace period: still open. Past it: locked, as the app is.
        DocumentsGate.background(SystemClock.elapsedRealtime() - 1_000)
        assertTrue(DocumentsGate.isOpen(ctx))
        assertEquals(listOf(hostId to hostName), roots())
        DocumentsGate.background(SystemClock.elapsedRealtime() - DocumentsGate.GRACE_MS - 1_000)
        assertFalse(DocumentsGate.isOpen(ctx))
        assertNull("listed after the grace period", children(homeId()))
        DocumentsGate.foreground()
        assertFalse("coming back doesn't unlock by itself", DocumentsGate.isOpen(ctx))
    }

    // ---- through the system picker

    /** Start [contract] from the app, as another app would, and wait for the picked document. */
    private fun <I> pick(contract: androidx.activity.result.contract.ActivityResultContract<I, Uri?>, input: I, inPicker: () -> Unit): Uri {
        val got = LinkedBlockingQueue<Uri>()
        var launcher: ActivityResultLauncher<I>? = null
        activity!!.onActivity { a ->
            launcher = a.activityResultRegistry.register("documents-test-$stamp-${contract.javaClass.simpleName}", contract) { got.offer(it ?: Uri.EMPTY) }
            launcher!!.launch(input)
        }
        try {
            inPicker()
            val uri = got.poll(30, TimeUnit.SECONDS) ?: fail("the picker never returned").let { Uri.EMPTY }
            assertTrue("the picker was cancelled", uri != Uri.EMPTY)
            return uri
        } finally { activity!!.onActivity { launcher?.unregister() } }
    }

    @Test fun testOpenAndSaveThroughThePicker() {
        val folderUri = docUri(folderId())
        val open = object : ActivityResultContracts.OpenDocument() {
            override fun createIntent(context: Context, input: Array<String>): Intent =
                super.createIntent(context, input).putExtra(DocumentsContract.EXTRA_INITIAL_URI, folderUri)
        }
        val picked = pick(open, arrayOf("*/*")) {
            // The folder is under ~/.config: the picker hides what sits in a hidden folder until
            // "Show hidden files" (its overflow menu) is on, as a person would turn it on.
            val row = device.wait(Until.findObject(By.text("hello.txt")), 5_000) ?: run {
                device.wait(Until.findObject(By.desc(Pattern.compile("(?i)more options"))), 10_000)?.click()
                device.wait(Until.findObject(By.text(Pattern.compile("(?i)show hidden files"))), 10_000)?.click()
                device.wait(Until.findObject(By.text("hello.txt")), 30_000)
            } ?: fail("the picker never showed hello.txt").let { null }
            row!!.click()
        }
        assertEquals(authority, picked.authority)
        assertEquals(hello, String(readDoc(picked)))

        val name = "picked-$stamp.txt"
        made += "$folder/$name"
        val create = object : ActivityResultContracts.CreateDocument("text/plain") {
            override fun createIntent(context: Context, input: String): Intent =
                super.createIntent(context, input).putExtra(DocumentsContract.EXTRA_INITIAL_URI, folderUri)
        }
        val saved = pick(create, name) {
            val save = device.wait(Until.findObject(By.text(Pattern.compile("(?i)save")).clickable(true)), 30_000)
                ?: fail("the picker has no Save").let { null }
            save!!.click()
        }
        assertEquals(authority, saved.authority)
        // As most apps save: write, close, no fsync.
        writeAndClose(saved, "saved from another app $stamp\n".toByteArray())
        waitOnHost("$folder/$name", "saved from another app $stamp\n")
    }
}
