package dev.donut

import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity

/** Biometric / device-credential lock at launch and after 60 s in the background. */
class AppLock(private val activity: FragmentActivity) {
    var locked by mutableStateOf(true); private set
    private var backgroundedAt: Long? = null
    private val prefs = activity.getSharedPreferences("donut", 0)
    var enabled: Boolean
        get() = prefs.getBoolean("lockEnabled", true)
        set(v) { prefs.edit().putBoolean("lockEnabled", v).apply(); if (!v) locked = false }

    fun unlock() {
        if (!enabled) { locked = false; return }
        val auth = BIOMETRIC_STRONG or DEVICE_CREDENTIAL
        if (BiometricManager.from(activity).canAuthenticate(auth) != BiometricManager.BIOMETRIC_SUCCESS) {
            locked = false // no screen lock set up: nothing to unlock with
            return
        }
        BiometricPrompt(activity, ContextCompat.getMainExecutor(activity), object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) { locked = false }
        }).authenticate(BiometricPrompt.PromptInfo.Builder().setTitle("Unlock donut").setAllowedAuthenticators(auth).build())
    }

    fun onStop() { backgroundedAt = System.currentTimeMillis() }
    fun onStart() {
        val t = backgroundedAt
        if (t != null && System.currentTimeMillis() - t > 60_000 && enabled) locked = true
        backgroundedAt = null
        if (locked) unlock()
    }
}
