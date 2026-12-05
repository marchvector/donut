package dev.donut

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.MicOff
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.core.content.ContextCompat

/** Shown when this phone can't recognise speech on the device (no network recognizer is used). */
const val DICTATION_UNAVAILABLE = "Dictation needs on-device speech recognition for this language, and this phone doesn't have it."

/**
 * Dictation that never sends audio off the phone: the on-device recognizer only
 * (`SpeechRecognizer.createOnDeviceSpeechRecognizer`, Android 12 / API 31 and up). There is no
 * fallback to the system's speech app or a network recognizer: on a phone without on-device
 * recognition (any phone below API 31, or a language without an on-device model) the mic button
 * says so instead. `EXTRA_PREFER_OFFLINE` alone was a preference the system could ignore.
 */
class OnDeviceDictation internal constructor(
    private val context: Context,
    private val onText: (String) -> Unit,
    private val onNothing: () -> Unit,
) {
    var listening by mutableStateOf(false); private set
    var partial by mutableStateOf(""); private set
    private var recognizer: SpeechRecognizer? = null
    /** Set by [rememberOnDeviceDictation]: asks for the microphone, then starts. */
    internal var askMic: (String) -> Unit = {}

    /**
     * Listen once: says why instead when the phone has no on-device recognition, and asks for the
     * microphone the first time. The text goes to `onText`; nothing heard (silence, no match, an
     * error, no permission) calls `onNothing`.
     */
    fun listen(prompt: String) {
        when {
            listening -> stop()
            !available -> { say(DICTATION_UNAVAILABLE); onNothing() }
            ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED -> start(prompt)
            else -> askMic(prompt)
        }
    }

    internal fun denied() { say("Allow the microphone for donut in Settings."); onNothing() }

    val available: Boolean get() = isAvailable(context)

    internal fun start(prompt: String) {
        if (!available || Build.VERSION.SDK_INT < Build.VERSION_CODES.S) { say(DICTATION_UNAVAILABLE); onNothing(); return }
        val r = SpeechRecognizer.createOnDeviceSpeechRecognizer(context)
        recognizer = r
        r.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) { listening = true }
            override fun onBeginningOfSpeech() {}
            override fun onRmsChanged(rmsdB: Float) {}
            override fun onBufferReceived(buffer: ByteArray?) {}
            override fun onEndOfSpeech() {}
            override fun onPartialResults(b: Bundle?) {
                b?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.let { partial = it }
            }
            override fun onResults(b: Bundle?) {
                val said = b?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.trim().orEmpty()
                finish()
                if (said.isNotEmpty()) onText(said) else onNothing()
            }
            override fun onError(error: Int) {
                finish()
                onNothing()
                when (error) {
                    SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT, SpeechRecognizer.ERROR_CLIENT -> {}
                    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> say("Allow the microphone for donut in Settings.")
                    SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED, SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> say(DICTATION_UNAVAILABLE)
                    else -> say("Dictation stopped (error $error).")
                }
            }
            override fun onEvent(eventType: Int, params: Bundle?) {}
        })
        r.startListening(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
            .putExtra(RecognizerIntent.EXTRA_PROMPT, prompt))
        listening = true
    }

    fun stop() { recognizer?.stopListening() }

    internal fun release() { finish() }

    private fun finish() {
        listening = false
        partial = ""
        recognizer?.destroy()
        recognizer = null
    }

    private fun say(text: String) = Toast.makeText(context, text, Toast.LENGTH_LONG).show()

    companion object {
        fun isAvailable(context: Context): Boolean =
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && SpeechRecognizer.isOnDeviceRecognitionAvailable(context)
    }
}

@Composable
fun rememberOnDeviceDictation(onNothing: () -> Unit = {}, onText: (String) -> Unit): OnDeviceDictation {
    val context = LocalContext.current
    val latestText by rememberUpdatedState(onText)
    val latestNothing by rememberUpdatedState(onNothing)
    val d = remember { OnDeviceDictation(context.applicationContext, { latestText(it) }, { latestNothing() }) }
    var pendingPrompt by remember { mutableStateOf("") }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) d.start(pendingPrompt) else d.denied()
    }
    d.askMic = { prompt -> pendingPrompt = prompt; permission.launch(Manifest.permission.RECORD_AUDIO) }
    DisposableEffect(d) { onDispose { d.release() } }
    return d
}

/**
 * The mic button for [d]: starts and stops listening. When the phone has no on-device
 * recognition it shows a crossed-out mic that says why when tapped.
 */
@Composable
fun DictationButton(d: OnDeviceDictation, prompt: String, modifier: Modifier = Modifier) {
    val available = remember { d.available }
    FilledTonalIconButton(modifier = modifier.testTag("dictate"), onClick = { d.listen(prompt) }) {
        when {
            !available -> Icon(Icons.Default.MicOff, "Dictation unavailable: needs on-device speech recognition")
            d.listening -> Icon(Icons.Default.Stop, "Stop dictation")
            else -> Icon(Icons.Default.Mic, "Dictate")
        }
    }
}
