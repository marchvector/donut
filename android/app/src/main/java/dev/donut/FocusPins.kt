package dev.donut

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject
import uniffi.donut_ffi.isValidAddress

/** The one pinned agent (focus mode); the name finds it again if hc renumbers it. */
data class FocusPin(val hostId: String, val address: String, val name: String)

/**
 * Saved in prefs, so the focus view comes back after a relaunch. Mirrors iOS `FocusPins`.
 * Stored data is re-checked: an address that isn't one is dropped, never sent to hc.
 */
object FocusPins {
    private const val KEY = "focus.pin.v1"
    private var prefs: android.content.SharedPreferences? = null
    var pin by mutableStateOf<FocusPin?>(null); private set
    private var restored = false
    private var openFocusFor: String? = null

    fun load(context: Context) {
        if (prefs != null) return
        val p = context.applicationContext.getSharedPreferences("donut", Context.MODE_PRIVATE)
        prefs = p
        pin = p.getString(KEY, null)?.let { s ->
            runCatching {
                val o = JSONObject(s)
                FocusPin(o.getString("hostId"), o.getString("address"), o.getString("name"))
            }.getOrNull()
        }?.takeIf { isValidAddress(it.address) }
    }

    private fun save(p: FocusPin?) {
        pin = p
        val e = prefs?.edit() ?: return
        if (p == null) e.remove(KEY) else e.putString(KEY, JSONObject()
            .put("hostId", p.hostId).put("address", p.address).put("name", p.name).toString())
        e.apply()
    }

    fun isPinned(hostId: String, address: String) = pin?.hostId == hostId && pin?.address == address

    /** Pin `address` (replacing any other pin), or unpin it when it's the pinned one. */
    fun toggle(hostId: String, address: String, name: String) {
        if (isPinned(hostId, address)) { save(null); return }
        if (!isValidAddress(address)) return
        save(FocusPin(hostId, address, name.take(200)))
    }

    fun unpin() = save(null)

    /** DEBUG UI tests (TestHooks.CLEAR_FOCUS): no pin, and the next launch restores nothing. */
    fun clearForTest() { save(null); restored = false; openFocusFor = null }

    /**
     * The pinned agent came back under another address (hc restarted) or was renamed: follow it,
     * storing its address and name now so the next lookup matches the right agent.
     */
    fun follow(hostId: String, from: String, to: String, name: String) {
        val n = name.take(200)
        if (!isPinned(hostId, from) || (from == to && pin?.name == n) || !isValidAddress(to)) return
        save(FocusPin(hostId, to, n))
    }

    /** At launch, once per process: the host to open, whose screen then opens its focus view. */
    fun takeLaunchHost(): String? {
        if (restored) return null
        restored = true
        return pin?.hostId?.also { openFocusFor = it }
    }

    /** True once for the host `takeLaunchHost` returned. */
    fun takeOpenFocus(hostId: String): Boolean =
        (openFocusFor == hostId).also { if (it) openFocusFor = null }
}
