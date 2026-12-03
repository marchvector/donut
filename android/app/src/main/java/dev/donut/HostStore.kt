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
) {
    val target get() = HostTarget(host, port.toUShort(), user, pin)
    val subtitle get() = "$user@$host" + if (port == 22) "" else ":$port"

    fun toJson() = JSONObject().apply {
        put("id", id); put("name", name); put("host", host); put("port", port); put("user", user)
        home?.let { put("home", it) }; pin?.let { put("pin", it) }; startCommand?.let { put("startCommand", it) }
        put("useMosh", useMosh)
    }

    companion object {
        fun fromJson(o: JSONObject) = Host(
            id = o.getString("id"), name = o.getString("name"), host = o.getString("host"),
            port = o.optInt("port", 22), user = o.getString("user"),
            home = o.str("home"), pin = o.str("pin"), startCommand = o.str("startCommand"),
            useMosh = o.optBoolean("useMosh", true),
        )
    }
}

/** An optional string: absent, JSON null and "" are all null (optString turns null into "null"). */
private fun JSONObject.str(key: String): String? = if (isNull(key)) null else optString(key).ifEmpty { null }

/** [seed]: UI tests start from exactly these hosts (TestHooks.SEED_HOSTS), replacing what's saved. */
class HostStore(context: Context, seed: List<Host>? = null) {
    private val prefs = context.getSharedPreferences("donut", Context.MODE_PRIVATE)
    val hosts = mutableStateListOf<Host>()

    init {
        if (seed != null) { hosts += seed; save() } else load()
    }

    private fun load() {
        val arr = JSONArray(prefs.getString("hosts.v1", "[]"))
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

    private fun save() {
        prefs.edit().putString("hosts.v1", JSONArray(hosts.map { it.toJson() }).toString()).apply()
    }
}
