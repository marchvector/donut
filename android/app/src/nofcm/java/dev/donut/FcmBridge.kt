package dev.donut

import android.content.Context
import android.content.Intent
import android.os.IBinder

/**
 * The build without Firebase (no android/app/google-services.json): no token, so no host is asked
 * to push to this phone. Notifications and their taps (Push.kt) still build and are tested.
 */
object FcmBridge {
    const val AVAILABLE = false

    @Suppress("UNUSED_PARAMETER")
    fun start(context: Context) {}
}

/** The manifest names it either way; here it is disabled (fcmEnabled=false) and never runs. */
class DonutMessagingService : android.app.Service() {
    override fun onBind(intent: Intent?): IBinder? = null
}
