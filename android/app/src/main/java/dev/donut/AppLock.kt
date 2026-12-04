package dev.donut

import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity

/**
 * Biometric / device-credential lock at launch and after 60 s in the background. Every change is
 * told to [DocumentsGate], which keeps the Documents provider (#37) closed while the app is locked.
 */
class AppLock(private val activity: FragmentActivity) {
    companion object { const val ENABLED_KEY = "lockEnabled" }

    private val app = activity.applicationContext
    private var lockedState by mutableStateOf(true)
    var locked: Boolean
        get() = lockedState
        private set(v) {
            lockedState = v
            if (v) DocumentsGate.lock(app) else DocumentsGate.unlock(app)
        }
    /** DEBUG UI tests only (TestHooks.NO_LOCK): never locked. */
    var bypass = false
        set(v) { field = v; if (v) locked = false }
    private var backgroundedAt: Long? = null
    private val prefs = activity.getSharedPreferences("donut", 0)
    var enabled: Boolean
        get() = prefs.getBoolean(ENABLED_KEY, true)
        set(v) { prefs.edit().putBoolean(ENABLED_KEY, v).apply(); if (!v) locked = false }

    // A new activity (a launch, a recreate) starts locked, and so do the provider's documents.
    init { DocumentsGate.lock(app) }

    fun unlock() {
        if (!enabled || bypass) { locked = false; return }
        val keyguard = activity.getSystemService(android.app.KeyguardManager::class.java)
        // No screen lock at all: there is nothing to unlock with. Anything else fails closed.
        if (!keyguard.isDeviceSecure) { locked = false; return }
        val callback = object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) { locked = false }
        }
        val prompt = BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), callback)
        val info = if (android.os.Build.VERSION.SDK_INT >= 30) {
            // Strong biometrics or the device PIN/pattern/password.
            BiometricPrompt.PromptInfo.Builder().setTitle("Unlock donut")
                .setAllowedAuthenticators(BIOMETRIC_STRONG or DEVICE_CREDENTIAL).build()
        } else {
            // API 28-29 can't combine STRONG with DEVICE_CREDENTIAL; the legacy flag can.
            @Suppress("DEPRECATION")
            BiometricPrompt.PromptInfo.Builder().setTitle("Unlock donut").setDeviceCredentialAllowed(true).build()
        }
        prompt.authenticate(info)
    }

    fun onStop() {
        backgroundedAt = System.currentTimeMillis()
        // The provider serves other apps while donut is in the background, but only for as long
        // as the app itself would stay unlocked.
        if (!bypass) DocumentsGate.background()
    }

    fun onStart() {
        val t = backgroundedAt
        if (t != null && System.currentTimeMillis() - t > DocumentsGate.GRACE_MS && enabled && !bypass) locked = true
        backgroundedAt = null
        if (locked) unlock() else DocumentsGate.foreground()
    }
}
