package dev.donut

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import uniffi.donut_ffi.isValidAddress

/**
 * Push notifications for blocked agents (issue #31; mirrors iOS Push.swift / PushRoute.swift).
 *
 * The FCM token goes to each host's `~/.config/donut/devices.json` (HubController registers it on
 * connect, with the id this app gave the host as the route); donut-notifier on the host sends a
 * data message when an agent becomes blocked, and this object turns it into a notification whose
 * tap opens that agent's chat. Firebase itself is only in the build when
 * `android/app/google-services.json` exists (FcmBridge, docs/PUSH.md); everything here builds and
 * is tested without it.
 *
 * The message comes from a host, so it is untrusted: its text is cleaned and bounded, and a tap
 * only opens a saved, pinned host whose id matches the route, at a well-formed agent address.
 */
object Push {
    const val ACTION_TAP = "dev.donut.PUSH_TAP"
    const val EXTRA_ROUTE = "donut.route"
    const val EXTRA_ADDRESS = "donut.address"
    const val CHANNEL = "needs-you"
    private const val TOKEN_KEY = "donut.fcmToken"

    private var prefs: android.content.SharedPreferences? = null
    var label: String = "Android"; private set

    fun load(context: Context) {
        if (prefs != null) return
        prefs = context.applicationContext.getSharedPreferences("donut", Context.MODE_PRIVATE)
        label = clean(Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL ?: "Android", 60)
            .ifEmpty { "Android" }
    }

    /** This phone's FCM registration token, once Firebase has given one. */
    val token: String? get() = prefs?.getString(TOKEN_KEY, null)?.takeIf(::plausibleToken)

    fun storeToken(context: Context, token: String) {
        load(context)
        if (plausibleToken(token)) prefs?.edit()?.putString(TOKEN_KEY, token)?.apply()
    }

    /** Which build registered (the notifier may send a debug build through another Firebase project). */
    val environment: String get() = if (BuildConfig.DEBUG) "debug" else "release"

    /** URL-safe base64 plus `:`, bounded: the notifier refuses anything else. */
    fun plausibleToken(t: String) = t.isNotEmpty() && t.length <= 1024 && t.all { it.isLetterOrDigit() && it.code < 128 || it in "-_:" }

    /** Host text for the lock screen: no control characters (no bidi tricks or line breaks), bounded. */
    fun clean(s: String, max: Int): String =
        s.filter { !Character.isISOControl(it) && Character.getType(it) != Character.FORMAT.toInt() }.trim().take(max)

    /**
     * Where a tap goes: the saved host this app gave `route` to, if its key is pinned, and a
     * well-formed agent address. A tap for a host that was deleted (its notifier still has this
     * phone's token) or never pinned, or one with a malformed address, goes nowhere.
     */
    fun target(route: String?, address: String?, hosts: List<Host>): Pair<String, String>? {
        if (route.isNullOrEmpty() || address.isNullOrEmpty() || address.length > 256) return null
        if (!isValidAddress(address)) return null
        val h = hosts.firstOrNull { it.id == route && it.pin != null } ?: return null
        return h.id to address
    }

    fun tapIntent(context: Context, route: String, address: String): Intent =
        Intent(context, MainActivity::class.java).setAction(ACTION_TAP)
            .putExtra(EXTRA_ROUTE, route).putExtra(EXTRA_ADDRESS, address)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)

    /** One notification per host and agent: a newer push about the same agent replaces it. */
    fun notificationId(route: String, address: String) = "$route/$address".hashCode()

    fun ensureChannel(context: Context) {
        val nm = context.getSystemService(NotificationManager::class.java)
        if (nm.getNotificationChannel(CHANNEL) == null) {
            nm.createNotificationChannel(NotificationChannel(CHANNEL, "Agents that need you", NotificationManager.IMPORTANCE_HIGH)
                .apply { description = "An agent on one of your hosts is blocked on you" })
        }
    }

    /**
     * A donut-notifier data message → a notification (FcmBridge calls this for every message, in
     * front or not). Returns the notification id, or null when the message isn't one of ours.
     */
    fun show(context: Context, data: Map<String, String>): Int? {
        val route = data["route"]?.takeIf { it.isNotEmpty() && it.length <= 64 } ?: return null
        val address = data["address"]?.takeIf { it.isNotEmpty() && it.length <= 256 } ?: return null
        val title = clean(data["title"] ?: "", 80).ifEmpty { "donut" }
        val body = clean(data["body"] ?: "", 200).ifEmpty { "An agent needs you" }
        val id = notificationId(route, address)
        ensureChannel(context)
        val tap = PendingIntent.getActivity(context, id, tapIntent(context, route, address),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val n = Notification.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_donut)
            .setContentTitle(title)
            .setContentText(body)
            .setCategory(Notification.CATEGORY_MESSAGE)
            .setGroup("donut-needs-you")
            .setNumber(data["badge"]?.toIntOrNull()?.coerceIn(0, 999) ?: 0)
            .setAutoCancel(true)
            .setContentIntent(tap)
            .build()
        return runCatching { context.getSystemService(NotificationManager::class.java).notify(id, n); id }.getOrNull()
    }
}
