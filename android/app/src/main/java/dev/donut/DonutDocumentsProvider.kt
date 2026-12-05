package dev.donut

import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.os.Bundle
import android.os.CancellationSignal
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ProxyFileDescriptorCallback
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.system.ErrnoException
import android.system.OsConstants
import android.util.Log
import android.webkit.MimeTypeMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeout
import uniffi.donut_ffi.DonutException
import uniffi.donut_ffi.FileEntry
import uniffi.donut_ffi.RemoteFiles
import uniffi.donut_ffi.SshSession
import java.io.FileNotFoundException
import java.util.concurrent.ConcurrentHashMap

/**
 * Hosts' files in the system file picker and Files app (#37), like ShellFish on iOS: one root per
 * saved host whose key is pinned, at its home folder, over the same SFTP core as Files
 * (RemoteFiles). Nothing while the app is locked ([DocumentsGate]): no roots, every query and
 * open refused, and an already open file stops reading or writing.
 *
 * A document id is `<host id>:<path>`: `~` for the host's home, otherwise an absolute path with no
 * `.` / `..` segments. Reads are whole files up to the editor's limit (8 MiB, enforced by the core
 * while reading); writes go to memory, capped at the same limit, and are saved with the core's
 * atomic write (a temp file beside the target, renamed over it, keeping the target's mode) when
 * the caller syncs or closes the file. Names from the host are shown with control and format
 * characters escaped (as Files on iOS), and a listing is cut at [MAX_ROWS].
 */
class DonutDocumentsProvider : DocumentsProvider() {
    companion object {
        private const val TAG = "DonutDocuments"
        val authority: String get() = BuildConfig.APPLICATION_ID + ".documents"

        /** The editor's limit (EDIT_LIMIT in the core): bigger files are neither read nor written. */
        const val MAX_BYTES = 8 * 1024 * 1024
        /** Rows in one folder listing. */
        const val MAX_ROWS = 5_000
        /** Symlinks in one listing resolved to tell folders from files (one stat each). */
        private const val MAX_LINK_STATS = 200
        private const val MAX_PATH = 4096
        private const val MAX_NAME_BYTES = 255
        private const val OP_TIMEOUT_MS = 30_000L
        const val HOME = "~"
        const val LOCKED = "donut is locked: open donut and unlock it first"

        private val HOST_ID = Regex("[A-Za-z0-9-]{1,64}")

        private val ROOT_COLUMNS = arrayOf(Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE,
            Root.COLUMN_SUMMARY, Root.COLUMN_FLAGS, Root.COLUMN_MIME_TYPES)
        private val DOCUMENT_COLUMNS = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME,
            Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS)

        fun documentId(hostId: String, path: String) = "$hostId:$path"

        /** The pinned hosts may have changed: the pickers re-read the roots. */
        fun rootsChanged(context: Context) {
            Pool.prune(pinnedHosts(context))
            runCatching { context.contentResolver.notifyChange(DocumentsContract.buildRootsUri(authority), null) }
        }

        /** Saved hosts with a pinned key and a well-formed id: only these are served. */
        fun pinnedHosts(context: Context) = HostStore.saved(context).filter { it.pin != null && HOST_ID.matches(it.id) }

        /**
         * A name as text (the twin of FilesScreen.shown on iOS): a newline or other control or
         * format character is shown as a visible escape, never as a line break or a bidi
         * override that makes it look like another file's name. Capped.
         */
        fun shown(name: String, max: Int = 255): String {
            val out = StringBuilder()
            var i = 0
            while (i < name.length && out.length < max) {
                val c = name.codePointAt(i)
                when {
                    c == '\n'.code -> out.append("\\n")
                    c == '\r'.code -> out.append("\\r")
                    c == '\t'.code -> out.append("\\t")
                    Character.getType(c) == Character.CONTROL.toInt() ||
                        (Character.getType(c) == Character.FORMAT.toInt() && c != 0x200D) ->
                        out.append(String.format("\\u{%04X}", c))
                    else -> out.appendCodePoint(c)
                }
                i += Character.charCount(c)
            }
            return if (out.length > max) out.substring(0, max) else out.toString()
        }

        /** A path a document id may name: `~`, or absolute with no empty, `.` or `..` segments. */
        fun validPath(p: String): Boolean {
            if (p == HOME || p == "/") return true
            if (!p.startsWith("/") || p.length > MAX_PATH || p.endsWith("/")) return false
            return p.substring(1).split('/').all { validName(it) }
        }

        /** One path segment: what the host may list and a caller may create or rename to. */
        fun validName(n: String) = n.isNotEmpty() && n != "." && n != ".." && '/' !in n && '\u0000' !in n &&
            n.toByteArray().size <= MAX_NAME_BYTES

        fun join(dir: String, name: String) = if (dir == "/") "/$name" else "$dir/$name"
        fun parentOf(path: String) = path.substringBeforeLast('/').ifEmpty { "/" }

        fun mimeOf(name: String): String {
            val ext = name.substringAfterLast('.', "").lowercase()
            return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
        }
    }

    /** One SSH connection and its SFTP channel per host, reused across calls, dropped on lock. */
    private class Conn(val key: String, val ssh: SshSession, val files: RemoteFiles, val home: String)

    private object Pool {
        private val conns = ConcurrentHashMap<String, Conn>()
        private val locks = ConcurrentHashMap<String, Mutex>()

        private fun keyOf(h: Host) = listOf(h.host, h.port, h.user, h.pin).joinToString("\u0000")

        suspend fun get(h: Host): Conn = locks.getOrPut(h.id) { Mutex() }.withLock {
            val key = keyOf(h)
            conns[h.id]?.let { if (it.key == key) return@withLock it }
            conns.remove(h.id)?.let { old -> runCatching { old.ssh.disconnect() } }
            // host.target carries the pin: the core refuses any other host key.
            val ssh = SshSession.connect(h.target, KeystoreSigner.loadOrCreate())
            try {
                val files = ssh.openFiles()
                val home = files.home().let { if (it.length > 1) it.trimEnd('/').ifEmpty { "/" } else it }
                if (!validPath(home) || home == HOME) throw FileNotFoundException("the host's home folder isn't usable")
                Conn(key, ssh, files, home).also { conns[h.id] = it }
            } catch (e: Throwable) {
                runCatching { ssh.disconnect() }
                throw e
            }
        }

        fun drop(id: String) { conns.remove(id)?.let { c -> close(listOf(c)) } }

        fun closeAll() { val all = conns.values.toList(); conns.clear(); close(all) }

        /** Connections to hosts no longer saved and pinned (or changed) go. */
        fun prune(keep: List<Host>) {
            val want = keep.associate { it.id to keyOf(it) }
            conns.entries.filter { want[it.key] != it.value.key }.map { it.key }.forEach(::drop)
        }

        private fun close(cs: List<Conn>) {
            if (cs.isEmpty()) return
            Thread { runBlocking { cs.forEach { runCatching { it.ssh.disconnect() } } } }.start()
        }
    }

    private data class Doc(val host: Host, val path: String) {
        val id get() = documentId(host.id, path)
    }

    private val ctx: Context get() = context!!

    override fun onCreate(): Boolean {
        DocumentsGate.whenLocked { Pool.closeAll() }
        return true
    }

    // ---- the gate, ids and calls into the core

    private fun requireOpen() { if (!DocumentsGate.isOpen(ctx)) throw FileNotFoundException(LOCKED) }

    private fun parse(id: String): Doc {
        val i = id.indexOf(':')
        if (i <= 0) throw FileNotFoundException("not a donut document")
        val path = id.substring(i + 1)
        if (!validPath(path)) throw FileNotFoundException("not a donut document")
        val host = pinnedHosts(ctx).firstOrNull { it.id == id.substring(0, i) } ?: throw FileNotFoundException("no such host")
        return Doc(host, path)
    }

    /**
     * Run [op] against the document's host, behind the gate and a timeout. A connection that
     * dropped is reconnected once for [retry]able (read-only) work; a write is never repeated.
     */
    private fun <T> remote(doc: Doc, retry: Boolean = true, op: suspend (Conn, String) -> T): T {
        requireOpen()
        try {
            return runBlocking(Dispatchers.IO) {
                withTimeout(OP_TIMEOUT_MS) {
                    val c = Pool.get(doc.host)
                    try {
                        op(c, resolve(c, doc))
                    } catch (e: DonutException) {
                        // An SFTP error (no such file) is a Network error too: reconnect only
                        // when the connection itself no longer answers.
                        val dead = e is DonutException.Closed ||
                            (retry && e is DonutException.Network && runCatching { c.files.home() }.isFailure)
                        if (!dead) throw e
                        Pool.drop(doc.host.id)
                        if (!retry) throw e
                        val again = Pool.get(doc.host)
                        op(again, resolve(again, doc))
                    }
                }
            }
        } catch (e: TimeoutCancellationException) {
            Pool.drop(doc.host.id)
            throw FileNotFoundException("${shown(doc.host.name, 60)} didn't answer in time")
        } catch (e: DonutException) {
            if (e is DonutException.Closed) Pool.drop(doc.host.id)
            // The host's own error text (an SFTP status) is untrusted: escaped and capped.
            throw FileNotFoundException(shown(describe(e), 300))
        }
    }

    /**
     * [p] with symlinks followed, or [p] itself when it doesn't resolve (an SFTP error, such as a
     * file not made yet: a save then goes only to [p], never through a link). A lost connection
     * still throws, so [remote] can reconnect.
     */
    private suspend fun realPathOr(c: Conn, p: String): String =
        try { c.files.realPath(p) } catch (e: DonutException.Network) { p }

    private fun resolve(c: Conn, d: Doc) = if (d.path == HOME) c.home else d.path

    private fun childrenUri(id: String) = DocumentsContract.buildChildDocumentsUri(authority, id)

    /** A folder's listing changed: tell whoever watches it (by path, and as `~` for home). */
    private fun changedIn(doc: Doc, c: Conn, dir: String) {
        val r = ctx.contentResolver
        r.notifyChange(childrenUri(documentId(doc.host.id, dir)), null)
        if (dir == c.home) r.notifyChange(childrenUri(documentId(doc.host.id, HOME)), null)
    }

    // ---- queries

    override fun queryRoots(projection: Array<out String>?): Cursor {
        val out = MatrixCursor(projection ?: ROOT_COLUMNS)
        out.setNotificationUri(ctx.contentResolver, DocumentsContract.buildRootsUri(authority))
        if (!DocumentsGate.isOpen(ctx)) return out
        for (h in pinnedHosts(ctx)) {
            out.newRow()
                .add(Root.COLUMN_ROOT_ID, h.id)
                .add(Root.COLUMN_DOCUMENT_ID, documentId(h.id, HOME))
                .add(Root.COLUMN_TITLE, shown(h.name, 100))
                .add(Root.COLUMN_SUMMARY, shown(h.subtitle, 200))
                .add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_CREATE or Root.FLAG_SUPPORTS_IS_CHILD)
                .add(Root.COLUMN_MIME_TYPES, "*/*")
        }
        return out
    }

    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor {
        val doc = parse(documentId)
        val out = MatrixCursor(projection ?: DOCUMENT_COLUMNS)
        if (doc.path == HOME) {
            requireOpen()
            out.newRow()
                .add(Document.COLUMN_DOCUMENT_ID, doc.id)
                .add(Document.COLUMN_DISPLAY_NAME, shown(doc.host.name, 100))
                .add(Document.COLUMN_MIME_TYPE, Document.MIME_TYPE_DIR)
                .add(Document.COLUMN_FLAGS, Document.FLAG_DIR_SUPPORTS_CREATE)
            return out
        }
        val e = remote(doc) { c, p -> c.files.stat(p) }
        row(out, doc.id, doc.path.substringAfterLast('/'), e, e.isDir)
        return out
    }

    override fun queryChildDocuments(parentDocumentId: String, projection: Array<out String>?, sortOrder: String?): Cursor {
        val doc = parse(parentDocumentId)
        val out = MatrixCursor(projection ?: DOCUMENT_COLUMNS)
        var total = 0
        val (dir, entries) = remote(doc) { c, p ->
            val all = c.files.list(p).filter { validName(it.name) }
            total = all.size
            var stats = 0
            // A symlink is listed as itself: follow it (a few hundred at most) to tell a folder
            // link from a file link. One that won't resolve stays a file, which can't be opened.
            p to all.take(MAX_ROWS).map { e ->
                if (e.isSymlink && stats++ < MAX_LINK_STATS) e to (runCatching { c.files.stat(join(p, e.name)).isDir }.getOrDefault(false))
                else e to e.isDir
            }
        }
        if (total > MAX_ROWS) out.extras = Bundle().apply {
            putString(DocumentsContract.EXTRA_INFO, "Showing the first $MAX_ROWS of $total")
        }
        for ((e, isDir) in entries) {
            // The child's path is built here from its checked name, never taken from the host.
            row(out, documentId(doc.host.id, join(dir, e.name)), e.name, e, isDir)
        }
        out.setNotificationUri(ctx.contentResolver, childrenUri(parentDocumentId))
        return out
    }

    private fun row(out: MatrixCursor, id: String, name: String, e: FileEntry, isDir: Boolean) {
        val writable = e.mode?.let { (it.toInt() and 0b010_000_000) != 0 } ?: true
        val flags = if (isDir) {
            Document.FLAG_DIR_SUPPORTS_CREATE or Document.FLAG_SUPPORTS_DELETE or Document.FLAG_SUPPORTS_RENAME
        } else {
            (if (writable && e.size.toLong() <= MAX_BYTES) Document.FLAG_SUPPORTS_WRITE else 0) or
                Document.FLAG_SUPPORTS_DELETE or Document.FLAG_SUPPORTS_RENAME
        }
        out.newRow()
            .add(Document.COLUMN_DOCUMENT_ID, id)
            .add(Document.COLUMN_DISPLAY_NAME, shown(name))
            .add(Document.COLUMN_MIME_TYPE, if (isDir) Document.MIME_TYPE_DIR else mimeOf(name))
            .add(Document.COLUMN_SIZE, if (isDir) null else e.size.toLong())
            .add(Document.COLUMN_LAST_MODIFIED, e.modified?.let { it.toLong() * 1000 })
            .add(Document.COLUMN_FLAGS, flags)
    }

    override fun isChildDocument(parentDocumentId: String, documentId: String): Boolean {
        val parent = runCatching { parse(parentDocumentId) }.getOrNull() ?: return false
        val child = runCatching { parse(documentId) }.getOrNull() ?: return false
        if (parent.host.id != child.host.id) return false
        if (parent.path == child.path) return false
        return try {
            remote(parent) { c, p ->
                val cp = resolve(c, child)
                cp != p && (p == "/" || cp.startsWith("$p/"))
            }
        } catch (e: FileNotFoundException) { false }
    }

    /**
     * The folders from the root (or [parentDocumentId]) down to a document, so a picker opened
     * at a document (EXTRA_INITIAL_URI) shows where it is. Only inside the host's home.
     */
    override fun findDocumentPath(parentDocumentId: String?, childDocumentId: String): DocumentsContract.Path {
        val child = parse(childDocumentId)
        val parent = parentDocumentId?.let { parse(it) } ?: Doc(child.host, HOME)
        if (parent.host.id != child.host.id) throw FileNotFoundException("not on the same host")
        val ids = remote(child) { c, cp ->
            val top = resolve(c, parent)
            val inside = cp == top || (if (top == "/") cp != "/" else cp.startsWith("$top/"))
            if (!inside) throw FileNotFoundException("not inside ${shown(top, 60)}")
            val out = mutableListOf(parent.id)
            var at = top
            for (seg in cp.removePrefix(top).split('/').filter { it.isNotEmpty() }) {
                at = join(at, seg)
                out += documentId(child.host.id, at)
            }
            out
        }
        return DocumentsContract.Path(if (parentDocumentId == null) child.host.id else null, ids)
    }

    // ---- opening

    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        val doc = parse(documentId)
        if (doc.path == HOME) throw FileNotFoundException("a folder")
        val access = ParcelFileDescriptor.parseMode(mode)
        val writes = (access and ParcelFileDescriptor.MODE_WRITE_ONLY) != 0 || (access and ParcelFileDescriptor.MODE_READ_WRITE) != 0
        // "w" as well as "wt" starts empty (what ContentResolver.openOutputStream callers mean);
        // "rw" and "wa" start from the file's contents.
        val truncate = (access and ParcelFileDescriptor.MODE_TRUNCATE) != 0 || mode == "w"
        // The file the path really is (symlinks followed), kept until the save: a link the host
        // re-points while the document is open is refused then, never followed to its new target.
        val (opened, initial) = if (writes && truncate) {
            // Nothing to read, but a save still needs to know what was opened. An unreachable
            // host leaves the path itself, which a later save through a symlink refuses.
            val target = runCatching { remote(doc) { c, p -> realPathOr(c, p) } }.getOrDefault(doc.path)
            target to ByteArray(0)
        } else remote(doc) { c, p ->
            // Resolve first and read that file, so what is read is what a save would replace.
            val target = realPathOr(c, p)
            target to try {
                c.files.read(target)
            } catch (e: DonutException.Network) {
                // A file only written to (opened "wa" / "rw") may not exist yet.
                if (writes && runCatching { c.files.stat(p) }.isFailure) ByteArray(0) else throw e
            }
        }
        val thread = HandlerThread("donut-document").apply { start() }
        val sm = ctx.getSystemService(StorageManager::class.java)
        val cb = Buffer(doc, opened, initial, writes, dirty = writes && truncate, thread)
        return try {
            sm.openProxyFileDescriptor(access, cb, Handler(thread.looper))
        } catch (e: Exception) {
            thread.quitSafely()
            throw FileNotFoundException("couldn't open ${shown(doc.path.substringAfterLast('/'), 60)}")
        }
    }

    /**
     * An open document, in memory: what was read, then what the caller writes (up to
     * [MAX_BYTES]); saved atomically on fsync and on close. Every read and write checks the gate,
     * so a file opened before the app locked stops working when it does.
     */
    private inner class Buffer(
        private val doc: Doc,
        /** What [doc] resolved to when it was opened: the only file a save may replace. */
        private val opened: String,
        initial: ByteArray,
        private val writable: Boolean,
        private var dirty: Boolean,
        private val thread: HandlerThread,
    ) : ProxyFileDescriptorCallback() {
        private var data = initial
        private var size = initial.size
        private var failed = false

        private fun gate() { if (!DocumentsGate.isOpen(ctx)) throw ErrnoException("donut", OsConstants.EACCES) }

        override fun onGetSize(): Long = size.toLong()

        override fun onRead(offset: Long, n: Int, out: ByteArray): Int {
            gate()
            if (offset >= size) return 0
            val k = minOf(n.toLong(), size - offset).toInt()
            System.arraycopy(data, offset.toInt(), out, 0, k)
            return k
        }

        override fun onWrite(offset: Long, n: Int, src: ByteArray): Int {
            gate()
            if (!writable) throw ErrnoException("donut", OsConstants.EBADF)
            val end = offset + n
            // Past the limit, nothing is saved: never a file cut off at 8 MiB.
            if (offset < 0 || end > MAX_BYTES) { failed = true; throw ErrnoException("donut", OsConstants.EFBIG) }
            if (end > data.size) data = data.copyOf(minOf(MAX_BYTES.toLong(), maxOf(end, data.size * 2L)).toInt())
            System.arraycopy(src, 0, data, offset.toInt(), n)
            if (end > size) size = end.toInt()
            dirty = true
            return n
        }

        override fun onFsync() {
            if (failed) throw ErrnoException("donut", OsConstants.EFBIG)
            if (!dirty) return
            gate()
            try { save() } catch (e: Exception) { throw ErrnoException("donut", OsConstants.EIO) }
        }

        override fun onRelease() {
            try {
                // Locked meanwhile: what was written is dropped rather than saved behind the lock.
                if (dirty && !failed && DocumentsGate.isOpen(ctx)) save()
            } catch (e: Exception) {
                Log.w(TAG, "saving a document failed: ${e.javaClass.simpleName}")
            } finally {
                thread.quitSafely()
            }
        }

        private fun save() {
            val bytes = data.copyOf(size)
            remote(doc, retry = false) { c, p ->
                // Only into the file opened, and only while the path still resolves there.
                c.files.writeOpened(p, opened, bytes)
                changedIn(doc, c, parentOf(p))
            }
            dirty = false
        }
    }

    // ---- changes

    override fun createDocument(parentDocumentId: String, mimeType: String, displayName: String): String {
        val parent = parse(parentDocumentId)
        val name = displayName.trim()
        require(validName(name) && name.none { Character.isISOControl(it) }) { "not a usable file name" }
        return remote(parent, retry = false) { c, dir ->
            val dot = name.lastIndexOf('.').takeIf { it > 0 && mimeType != Document.MIME_TYPE_DIR } ?: name.length
            var candidate = name
            var n = 0
            // A name already there gets " (1)", " (2)" … before its extension, as the pickers expect.
            while (runCatching { c.files.stat(join(dir, candidate)) }.isSuccess) {
                if (++n > 99) throw FileNotFoundException("too many files named ${shown(name, 60)}")
                candidate = name.substring(0, dot) + " ($n)" + name.substring(dot)
                require(validName(candidate)) { "not a usable file name" }
            }
            val path = join(dir, candidate)
            if (mimeType == Document.MIME_TYPE_DIR) c.files.mkdir(path) else c.files.write(path, ByteArray(0))
            changedIn(parent, c, dir)
            documentId(parent.host.id, path)
        }
    }

    override fun renameDocument(documentId: String, displayName: String): String? {
        val doc = parse(documentId)
        if (doc.path == HOME || doc.path == "/") throw UnsupportedOperationException("a host's home can't be renamed")
        val name = displayName.trim()
        require(validName(name) && name.none { Character.isISOControl(it) }) { "not a usable file name" }
        val dir = parentOf(doc.path)
        val dest = join(dir, name)
        if (dest == doc.path) return null
        return remote(doc, retry = false) { c, p ->
            check(runCatching { c.files.stat(dest) }.isFailure) { "${shown(name, 60)} already exists" }
            c.files.rename(p, dest)
            changedIn(doc, c, dir)
            documentId(doc.host.id, dest)
        }
    }

    override fun deleteDocument(documentId: String) {
        val doc = parse(documentId)
        if (doc.path == HOME || doc.path == "/") throw UnsupportedOperationException("a host's home can't be deleted")
        remote(doc, retry = false) { c, p ->
            c.files.remove(p)
            changedIn(doc, c, parentOf(p))
        }
    }
}
