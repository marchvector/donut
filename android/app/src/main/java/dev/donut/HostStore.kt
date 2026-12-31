package dev.donut

import android.content.Context
import androidx.compose.runtime.mutableStateListOf
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID
import uniffi.donut_ffi.HostTarget

/** A saved server. The pin is a public fingerprint; the private key stays in the Keystore. */
data class Host(
    val id: String = UUID.randomUUID().toString(),
    val name: String,
    val host: String,
    val port: Int = 22,
    val user: String,
    val home: String? = null,
    val pin: String? = null,
    /** Run instead of the login shell, e.g. `hc` (agent picker) or `hc attach t3`. */
    val startCommand: String? = null,
    /** Prefer mosh (roams, survives sleep); falls back to SSH when the host has no mosh-server. */
    val useMosh: Boolean = true,
    /**
     * The host's module settings (#71): `HostModules.settingsJson()`. Null for a host saved before
     * modules existed, which reads as the defaults.
     */
    val modules: String? = null,
    /** The capability probe's last facts, cached with their time: `HostModules.factsJson()`. */
    val facts: String? = null,
) {
    val target get() = HostTarget(host, port.toUShort(), user, pin)
    val subtitle get() = "$user@$host" + if (port == 22) "" else ":$port"

    fun toJson() = JSONObject().apply {
        put("id", id); put("name", name); put("host", host); put("port", port); put("user", user)
        home?.let { put("home", it) }; pin?.let { put("pin", it) }; startCommand?.let { put("startCommand", it) }
        put("useMosh", useMosh)
        modules?.let { put("modules", it) }; facts?.let { put("facts", it) }
    }

    companion object {
        fun fromJson(o: JSONObject) = Host(
            id = o.getString("id"), name = o.getString("name"), host = o.getString("host"),
            port = o.optInt("port", 22), user = o.getString("user"),
            home = o.str("home"), pin = o.str("pin"), startCommand = o.str("startCommand"),
            useMosh = o.optBoolean("useMosh", true),
            modules = o.opt("modules") as? String, facts = o.opt("facts") as? String,
        )
    }
}

/** An optional string: absent, JSON null and "" are all null (optString turns null into "null"). */
private fun JSONObject.str(key: String): String? = if (isNull(key)) null else optString(key).ifEmpty { null }

/** [seed]: UI tests start from exactly these hosts (TestHooks.SEED_HOSTS), replacing what's saved. */
class HostStore(context: Context, seed: List<Host>? = null) {
    private val app = context.applicationContext
    private val prefs = context.getSharedPreferences("donut", Context.MODE_PRIVATE)
    val hosts = mutableStateListOf<Host>()

    init {
        if (seed != null) { hosts += seed; save() } else load()
    }

    private fun load() {
        val arr = JSONArray(prefs.getString(KEY, "[]"))
        for (i in 0 until arr.length()) hosts += Host.fromJson(arr.getJSONObject(i))
    }

    fun upsert(h: Host) {
        val i = hosts.indexOfFirst { it.id == h.id }
        if (i >= 0) hosts[i] = h else hosts += h
        save()
    }

    fun remove(h: Host) { hosts.removeAll { it.id == h.id }; save() }

    fun setPin(id: String, pin: String) {
        val i = hosts.indexOfFirst { it.id == id }
        if (i >= 0) { hosts[i] = hosts[i].copy(pin = pin); save() }
    }

    /** Keep a host's module settings (#71); a blob past 64 KiB is the core's to refuse. */
    fun setModules(id: String, json: String) {
        val i = hosts.indexOfFirst { it.id == id }
        if (i >= 0 && json.length <= 64 * 1024 && hosts[i].modules != json) { hosts[i] = hosts[i].copy(modules = json); save() }
    }

    /** Cache a host's probe facts (#71). */
    fun setFacts(id: String, json: String?) {
        val i = hosts.indexOfFirst { it.id == id }
        if (i >= 0 && (json?.length ?: 0) <= 64 * 1024 && hosts[i].facts != json) { hosts[i] = hosts[i].copy(facts = json); save() }
    }

    private fun save() {
        prefs.edit().putString(KEY, JSONArray(hosts.map { it.toJson() }).toString()).apply()
        // The file pickers' roots are the pinned hosts (DonutDocumentsProvider).
        DonutDocumentsProvider.rootsChanged(app)
    }

    companion object {
        private const val KEY = "hosts.v1"

        /** The saved hosts, read straight from storage (the Documents provider, off the main thread). */
        fun saved(context: Context): List<Host> {
            val prefs = context.getSharedPreferences("donut", Context.MODE_PRIVATE)
            return runCatching {
                val arr = JSONArray(prefs.getString(KEY, "[]"))
                (0 until arr.length()).mapNotNull { runCatching { Host.fromJson(arr.getJSONObject(it)) }.getOrNull() }
            }.getOrDefault(emptyList())
        }
    }
}
