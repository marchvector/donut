package dev.donut

import android.content.Context
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage

/**
 * Firebase Cloud Messaging, built in because android/app/google-services.json exists (see
 * docs/PUSH.md). Its twin in src/nofcm does nothing, so the app builds and its tests run without a
 * Firebase project.
 */
object FcmBridge {
    const val AVAILABLE = true

    /** Ask Firebase for this install's token (it also arrives in onNewToken when it changes). */
    fun start(context: Context) {
        val app = context.applicationContext
        runCatching { FirebaseMessaging.getInstance().token.addOnSuccessListener { Push.storeToken(app, it) } }
    }
}

/** Declared in the manifest, enabled only in a Firebase build. */
class DonutMessagingService : FirebaseMessagingService() {
    override fun onNewToken(token: String) = Push.storeToken(applicationContext, token)

    // donut-notifier sends data-only messages, so this runs in front and in the background alike.
    override fun onMessageReceived(message: RemoteMessage) { Push.show(applicationContext, message.data) }
}
