package dev.donut

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import uniffi.donut_ffi.AgentRow
import uniffi.donut_ffi.Bubble

/**
 * An agent's Claude conversation, full screen: where a push's tap lands (#31). Mirrors iOS
 * ChatView: bubbles refreshed every 3 s, the blocked prompt's one-tap answers under them, and
 * Changes, Voice and Terminal. Nothing here types into the agent except those explicit answers.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChatScreen(
    hub: HubController,
    address: String,
    onTerminal: () -> Unit,
    onChanges: (AgentRow) -> Unit,
    onVoice: (AgentRow) -> Unit,
    onBack: () -> Unit,
) {
    BackHandler(onBack = onBack)
    val agent = hub.agents.firstOrNull { it.address == address }
    val live = hub.phase == HubPhase.Live
    var bubbles by remember(address) { mutableStateOf<List<Bubble>>(emptyList()) }
    var error by remember(address) { mutableStateOf<String?>(null) }
    val hasChat = agent?.hasTranscript == true
    LaunchedEffect(address, live, hasChat) {
        if (!live || !hasChat) return@LaunchedEffect
        while (true) {
            try { bubbles = hub.transcript(address); error = null }
            catch (e: CancellationException) { throw e }
            catch (e: Exception) { error = describe(e) }
            delay(3000)
        }
    }
    val list = rememberLazyListState()
    LaunchedEffect(bubbles.size) { if (bubbles.isNotEmpty()) list.animateScrollToItem(bubbles.size - 1) }

    Scaffold(
        Modifier.testTag("chat.screen"),
        topBar = {
            TopAppBar(
                title = { Text(agent?.name ?: address, maxLines = 1) },
                navigationIcon = { TextButton(onClick = onBack) { Text("Back") } },
                actions = {
                    if (agent != null && hasChat) {
                        TextButton(onClick = { onChanges(agent) }, Modifier.testTag("chat.changes")) { Text("Changes") }
                        TextButton(onClick = { onVoice(agent) }, Modifier.testTag("chat.voice")) { Text("Voice") }
                    }
                    if (agent != null) TextButton(onClick = onTerminal, Modifier.testTag("chat.terminal")) { Text("Terminal") }
                },
            )
        },
        bottomBar = {
            // One-tap answers while it is blocked (#8): the live row, not the one we opened with.
            if (agent != null && agent.blocked) Surface(tonalElevation = 3.dp) {
                Box(Modifier.padding(12.dp)) { PromptAnswers(hub, agent, onOpenTerminal = onTerminal) }
            }
        },
    ) { pad ->
        Column(Modifier.padding(pad).fillMaxSize()) {
            when {
                !live -> Text("Connecting…", Modifier.padding(16.dp))
                agent == null -> Text("This agent is gone: hc no longer lists $address (removed or finished).",
                    Modifier.padding(16.dp).testTag("chat.gone"), color = Color(0xFFFFA500))
                !hasChat -> Text("${agent.name} has no Claude conversation to show. Open its terminal instead.",
                    Modifier.padding(16.dp).testTag("chat.none"))
                else -> {
                    error?.let { Text(it, Modifier.padding(16.dp), color = Color.Gray) }
                    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 12.dp).testTag("chat.bubbles"), state = list) {
                        itemsIndexed(bubbles) { _, b -> ChatBubble(b) }
                    }
                }
            }
        }
    }
}
