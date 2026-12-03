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
import java.util.concurrent.atomic.AtomicInteger
import uniffi.donut_ffi.AgentRow
import uniffi.donut_ffi.KeyMods
import uniffi.donut_ffi.TermKey
import uniffi.donut_ffi.VoiceAction
import uniffi.donut_ffi.VoiceSession

/** On-device text-to-speech; prefers a voice that needs no network. `onIdle` runs on the main thread. */
class Speaker(context: Context, private val onIdle: () -> Unit) {
    var speaking by mutableStateOf(false); private set
    private val main = Handler(Looper.getMainLooper())
    private val pending = AtomicInteger(0)
    private var ready = false
    private val queued = mutableListOf<String>()
    private lateinit var tts: TextToSpeech

    init {
        tts = TextToSpeech(context.applicationContext) { status -> onInit(status) }
        tts.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(id: String?) {}
            override fun onDone(id: String?) = done()
            @Deprecated("Deprecated in Java") override fun onError(id: String?) = done()
            override fun onStop(id: String?, interrupted: Boolean) = done()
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
                val waiting = queued.toList(); queued.clear(); waiting.forEach(::say)
            }
        }
    }

    private fun done() {
        if (pending.decrementAndGet() <= 0) {
            pending.set(0)
            main.post { speaking = false; onIdle() }
        }
    }

    fun say(text: String) {
        val t = text.trim(); if (t.isEmpty()) return
        if (!ready) { if (queued.size < 8) queued += t; return }
        pending.incrementAndGet(); speaking = true
        tts.speak(t, TextToSpeech.QUEUE_ADD, null, "donut-${System.nanoTime()}")
    }

    fun stop() { queued.clear(); tts.stop(); pending.set(0); speaking = false }
    fun shutdown() { tts.stop(); tts.shutdown() }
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
    val speaker = remember { Speaker(context) { if (autoListen && !listening) listen() } }

    fun deliver(text: String) {
        if (terminal.phase != Phase.Live) {
            voice.setDraft(text); draft = text // keep the words
            status = "The agent's terminal isn't connected yet; try again in a moment."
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
        if (autoListen && !speaker.speaking && !listening) listen()
    }

    val recognizer = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        listening = false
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
            runCatching {
                recognizer.launch(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                    .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                    .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
                    .putExtra(RecognizerIntent.EXTRA_PROMPT, if (confirming) "Say yes to send" else "Talk to ${agent.name}"))
            }.onFailure { listening = false; status = "Speech recognition isn't available on this phone." }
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
                said.forEach(speaker::say) // the recognizer is a separate activity, so it never hears these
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
                    if (on && !speaker.speaking) listen()
                })
            }
        }
    }
}
