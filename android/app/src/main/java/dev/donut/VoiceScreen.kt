package dev.donut

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.speech.RecognizerIntent
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.view.WindowManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.Locale
import uniffi.donut_ffi.AgentRow
import uniffi.donut_ffi.KeyMods
import uniffi.donut_ffi.TermKey
import uniffi.donut_ffi.VoiceAction
import uniffi.donut_ffi.VoiceSession

/**
 * On-device text-to-speech; prefers a voice that needs no network. `onIdle` runs on the main thread.
 * Every call except the TTS progress callbacks happens on the main thread. `hold` queues lines while
 * the recognizer is open so donut never speaks into its own microphone.
 */
class Speaker(context: Context, private val onIdle: () -> Unit) {
    var speaking by mutableStateOf(false); private set
    private val main = Handler(Looper.getMainLooper())
    /** Utterance ids handed to the engine and not yet finished. Cleared by stop(), so callbacks for
     *  utterances it interrupted are ignored instead of ending a newer line early. */
    private val outstanding = mutableSetOf<String>()
    private var ready = false
    private val queued = mutableListOf<String>()
    private var seq = 0L
    private lateinit var tts: TextToSpeech

    /** While true, say() queues lines instead of speaking them; releasing it speaks the queue. */
    var hold = false
        set(v) { field = v; if (!v) flush() }

    init {
        tts = TextToSpeech(context.applicationContext) { status -> onInit(status) }
        tts.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(id: String?) {}
            override fun onDone(id: String?) = done(id)
            @Deprecated("Deprecated in Java") override fun onError(id: String?) = done(id)
            override fun onStop(id: String?, interrupted: Boolean) = done(id)
        })
    }

    private fun onInit(status: Int) {
        main.post {
            ready = status == TextToSpeech.SUCCESS
            if (ready) {
                runCatching {
                    tts.voices?.filter { !it.isNetworkConnectionRequired && it.locale.language == Locale.getDefault().language }
                        ?.minByOrNull { it.latency }?.let { tts.voice = it }
                }
                flush()
            }
        }
    }

    private fun done(id: String?) {
        main.post {
            // An id not in the set belongs to an utterance stop() already discarded.
            if (id == null || !outstanding.remove(id)) return@post
            if (outstanding.isEmpty() && queued.isEmpty()) { speaking = false; onIdle() }
        }
    }

    private fun flush() {
        if (!ready || hold) return
        val waiting = queued.toList(); queued.clear(); waiting.forEach(::speakNow)
    }

    private fun speakNow(t: String) {
        val id = "donut-${++seq}"
        outstanding += id; speaking = true
        if (tts.speak(t, TextToSpeech.QUEUE_ADD, null, id) != TextToSpeech.SUCCESS) {
            outstanding -= id
            if (outstanding.isEmpty()) speaking = false
        }
    }

    fun say(text: String) {
        val t = text.trim(); if (t.isEmpty()) return
        if (!ready || hold) {
            queued += t
            if (queued.size > 8) queued.subList(0, queued.size - 8).clear()
            return
        }
        speakNow(t)
    }

    /** Whether anything is speaking or waiting to be spoken. */
    val busy: Boolean get() = speaking || queued.isNotEmpty()

    fun stop() { queued.clear(); outstanding.clear(); tts.stop(); speaking = false }
    fun shutdown() { outstanding.clear(); tts.stop(); tts.shutdown() }
}

/**
 * Hands-free conversation with one agent (#13): new replies are read aloud from the transcript and
 * you dictate the next prompt. Push-to-talk (tap the mic) or auto-listen (the recognizer reopens
 * after each reply). Nothing reaches the agent until you say "send" (confirmed with "yes" in
 * auto-listen) or tap Send; the core's `VoiceSession` decides what each utterance means.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun VoiceScreen(host: Host, hub: HubController, agent: AgentRow, onPin: (String) -> Unit, onBack: () -> Unit) {
    val context = LocalContext.current
    val prefs = remember { context.getSharedPreferences("donut", Context.MODE_PRIVATE) }
    var autoListen by remember { mutableStateOf(prefs.getBoolean("voice.autoListen", false)) }
    val voice = remember(agent.address) { VoiceSession(autoListen) }
    var draft by remember { mutableStateOf("") }
    var lastReply by remember { mutableStateOf("") }
    var status by remember { mutableStateOf<String?>(null) }
    var confirming by remember { mutableStateOf(false) }
    var listening by remember { mutableStateOf(false) }
    // The agent's terminal (`hc attach`), used only to deliver a sent prompt.
    val terminal = remember(agent.address) { TerminalController(host.copy(startCommand = hub.attachCommand(agent.address)), onPin) }
    var listen: () -> Unit = {}
    val scope = rememberCoroutineScope()
    val speaker = remember { Speaker(context) { if (autoListen && !listening) listen() } }

    fun deliver(text: String) {
        val phase = terminal.phase
        if (phase != Phase.Live) {
            voice.setDraft(text); draft = text // keep the words
            when (phase) {
                // The connection dropped or never came up: reconnect (as SessionStore.open does) so the
                // next try can go through.
                is Phase.Ended, is Phase.Failed -> {
                    scope.launch { terminal.disconnect(); terminal.connect() }
                    status = "The agent's terminal was disconnected; reconnecting. Try again in a moment."
                }
                is Phase.ConfirmPin, is Phase.PinMismatch ->
                    status = "This host's key needs checking. Open the Shell to verify it, then come back."
                else -> status = "The agent's terminal isn't connected yet; try again in a moment."
            }
            speaker.say("Not sent. The terminal isn't connected.")
            return
        }
        terminal.paste(text)
        terminal.key(TermKey.Enter, KeyMods(false, false, false))
        draft = ""; status = "Sent."; speaker.say("Sent.")
    }

    fun handle(a: VoiceAction) {
        status = null
        when (a) {
            is VoiceAction.Draft -> draft = a.text
            is VoiceAction.Confirm -> speaker.say(a.prompt)
            is VoiceAction.Send -> deliver(a.text)
            is VoiceAction.Cleared -> { draft = ""; speaker.say("Cleared.") }
            is VoiceAction.Quiet -> speaker.stop()
            is VoiceAction.Say -> speaker.say(a.text)
            is VoiceAction.StopListening -> { autoListen = false; prefs.edit().putBoolean("voice.autoListen", false).apply(); voice.setConfirm(false); speaker.say("Push to talk.") }
            is VoiceAction.NoOp -> if (a.reason.isNotEmpty()) { status = a.reason; speaker.say(a.reason) }
        }
        confirming = voice.isConfirming()
        // Nothing to say back (plain dictation): in auto-listen, keep listening.
        if (autoListen && !speaker.busy && !listening) listen()
    }

    val recognizer = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        listening = false
        speaker.hold = false // speak what arrived while the microphone was open
        val said = r.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()
        when {
            r.resultCode == Activity.RESULT_OK && said != null -> handle(voice.hear(said))
            // Backing out of the recognizer turns auto-listen off rather than reopening it forever.
            r.resultCode == Activity.RESULT_CANCELED -> if (autoListen) {
                autoListen = false; voice.setConfirm(false); status = "Auto-listen paused."
            }
        }
    }
    listen = {
        if (!listening) {
            listening = true
            speaker.stop()
            speaker.hold = true // the recognizer records from the mic: nothing may play into it
            runCatching {
                recognizer.launch(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                    .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                    .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
                    .putExtra(RecognizerIntent.EXTRA_PROMPT, if (confirming) "Say yes to send" else "Talk to ${agent.name}"))
            }.onFailure { listening = false; speaker.hold = false; status = "Speech recognition isn't available on this phone." }
        }
    }

    BackHandler(onBack = onBack)
    LaunchedEffect(terminal) { terminal.connect() }
    DisposableEffect(Unit) {
        val window = (context as? Activity)?.window
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        onDispose {
            window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            speaker.shutdown()
        }
    }
    DisposableEffect(terminal) { onDispose { CoroutineScope(Dispatchers.Main).launch { terminal.disconnect() } } }
    LaunchedEffect(agent.address) {
        while (true) {
            runCatching { hub.transcript(agent.address) }.getOrNull()?.let { bubbles ->
                val said = voice.observe(bubbles)
                said.lastOrNull()?.let { lastReply = it }
                said.forEach(speaker::say) // held (queued) while the recognizer is listening
            }
            delay(3000)
        }
    }

    Scaffold(topBar = {
        TopAppBar(title = { Text("Voice · ${agent.name}", maxLines = 1) },
            navigationIcon = { TextButton(onClick = onBack) { Text("Back") } },
            actions = { TextButton(onClick = { speaker.stop() }) { Text("Quiet") } })
    }) { pad ->
        Column(Modifier.padding(pad).padding(16.dp).fillMaxSize(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                if (lastReply.isEmpty()) Text("New replies from ${agent.name} are read aloud here.", color = Color.Gray)
                else {
                    Text(if (speaker.speaking) "Speaking…" else "Last reply", style = MaterialTheme.typography.labelMedium, color = Color.Gray)
                    Text(lastReply)
                }
            }
            if (confirming) Text("Say \"yes\" to send, \"no\" to keep editing.", color = Color(0xFFFFA500))
            status?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = Color.Gray) }
            OutlinedTextField(draft, { draft = it; voice.setDraft(it); confirming = false }, Modifier.fillMaxWidth(),
                placeholder = { Text("Your message (say \"send\" to send it)") }, maxLines = 6)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly, verticalAlignment = Alignment.CenterVertically) {
                TextButton(enabled = lastReply.isNotEmpty(), onClick = { speaker.stop(); voice.lastSpoken()?.let(speaker::say) }) { Text("Repeat") }
                LargeFloatingActionButton(onClick = { listen() }) { Icon(Icons.Default.Mic, "Talk") }
                Button(enabled = draft.isNotBlank(), onClick = {
                    voice.setDraft(draft); voice.takeForSend()?.let(::deliver)
                }) { Text("Send") }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Auto-listen", Modifier.weight(1f))
                Switch(autoListen, { on ->
                    autoListen = on; prefs.edit().putBoolean("voice.autoListen", on).apply()
                    voice.setConfirm(on); confirming = voice.isConfirming()
                    if (on && !speaker.busy) listen()
                })
            }
        }
    }
}
