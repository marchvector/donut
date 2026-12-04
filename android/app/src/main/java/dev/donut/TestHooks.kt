package dev.donut

import android.content.Intent
import org.json.JSONArray

/**
 * UI-test hooks (scripts/android-ui-tests.sh, android/app/src/androidTest). Mirrors the iOS
 * DEBUG launch environment: the test launches MainActivity with these intent extras. A release
 * build (BuildConfig.DEBUG false) ignores every one of them, so FLAG_SECURE and the app lock stay.
 */
object TestHooks {
    /** JSON array of hosts (Host.toJson's shape): start from exactly these, replacing what's saved. */
    const val SEED_HOSTS = "DONUT_SEED_HOSTS"
    /** "1": no biometric lock at launch or on return. */
    const val NO_LOCK = "DONUT_NO_LOCK"
    /** "1": leave FLAG_SECURE off so screenshots of a debug test run aren't black. */
    const val ALLOW_SCREENSHOTS = "DONUT_ALLOW_SCREENSHOTS"
    /** "1": forget the pinned focus agent, so one test's pin can't open every later launch on it. */
    const val CLEAR_FOCUS = "DONUT_TEST_CLEAR_FOCUS"

    /** "1": the app lock holds as on a device with a screen lock (an emulator has none), so only the prompt opens it. */
    const val TEST_LOCKED = "DONUT_TEST_LOCKED"

    private fun flag(intent: Intent?, name: String) = BuildConfig.DEBUG && intent?.getStringExtra(name) == "1"

    fun noLock(intent: Intent?) = flag(intent, NO_LOCK)
    fun allowScreenshots(intent: Intent?) = flag(intent, ALLOW_SCREENSHOTS)
    fun clearFocus(intent: Intent?) = flag(intent, CLEAR_FOCUS)
    fun testLocked(intent: Intent?) = flag(intent, TEST_LOCKED)

    fun seedHosts(intent: Intent?): List<Host>? {
        if (!BuildConfig.DEBUG) return null
        val s = intent?.getStringExtra(SEED_HOSTS) ?: return null
        return runCatching {
            val arr = JSONArray(s)
            (0 until arr.length()).map { Host.fromJson(arr.getJSONObject(it)) }
        }.getOrNull()
    }
}
