package dev.donut

import android.content.Context
import android.os.SystemClock
import android.provider.DocumentsContract
import java.util.concurrent.CopyOnWriteArrayList

/**
 * The app lock as the Documents provider (#37) sees it, process-wide: the provider runs without
 * an activity (another app's file picker), so it can't ask [AppLock]. Closed until the app has
 * been unlocked in this process, closed again when the app locks, and closed once the app has been
 * in the background longer than [GRACE_MS] (the app asks to unlock on its return then too). A
 * cold process started only to serve the provider stays closed until donut is opened and unlocked.
 * Open regardless only when the user turned the app lock off.
 */
object DocumentsGate {
    /** As AppLock: the app locks after this long in the background. */
    const val GRACE_MS = 60_000L

    @Volatile private var unlocked = false
    @Volatile private var backgroundedAt: Long? = null
    private val onLock = CopyOnWriteArrayList<() -> Unit>()

    fun lockEnabled(context: Context) =
        context.getSharedPreferences("donut", Context.MODE_PRIVATE).getBoolean(AppLock.ENABLED_KEY, true)

    fun unlock(context: Context) {
        val was = unlocked
        unlocked = true; backgroundedAt = null
        if (!was) changed(context)
    }

    fun lock(context: Context) {
        val was = unlocked
        unlocked = false; backgroundedAt = null
        if (was) { onLock.forEach { runCatching(it) }; changed(context) }
    }

    /** The app went to the background at [at] (SystemClock.elapsedRealtime). */
    fun background(at: Long = SystemClock.elapsedRealtime()) { if (unlocked) backgroundedAt = at }

    /** The app is in the foreground and unlocked. */
    fun foreground() { backgroundedAt = null }

    fun isOpen(context: Context): Boolean {
        if (!lockEnabled(context)) return true
        if (!unlocked) return false
        val b = backgroundedAt
        if (b != null && SystemClock.elapsedRealtime() - b > GRACE_MS) { lock(context); return false }
        return true
    }

    /** Runs when the gate closes (the provider drops its SFTP connections). */
    fun whenLocked(block: () -> Unit) { onLock += block }

    /** The file pickers re-read the roots: none while locked, one per pinned host when open. */
    private fun changed(context: Context) {
        runCatching { context.contentResolver.notifyChange(DocumentsContract.buildRootsUri(DonutDocumentsProvider.authority), null) }
    }
}
