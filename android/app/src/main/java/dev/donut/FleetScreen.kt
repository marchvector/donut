package dev.donut

import androidx.compose.ui.platform.testTag
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import uniffi.donut_ffi.FleetCard
import uniffi.donut_ffi.FleetHostInput
import uniffi.donut_ffi.FleetHostState
import uniffi.donut_ffi.FleetView
import uniffi.donut_ffi.LayoutItem
import uniffi.donut_ffi.fleetView

/**
 * Every saved host at once (#6): one combined Needs-you section on top, then each host's agents.
 * Each pinned host connects in parallel with its own HubController, so a slow or unreachable host
 * is a section saying so while the others fill in. A host whose key isn't pinned yet is never
 * connected from here.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FleetScreen(store: HostStore, onAttach: (Host, String) -> Unit, onBack: () -> Unit) {
    BackHandler(onBack = onBack)
    val hubs = remember { mutableStateMapOf<String, HubController>() }
    val scope = rememberCoroutineScope()

    // Start every pinned host at once; each finishes (or fails) on its own.
    LaunchedEffect(store.hosts.map { it.id to it.pin }) {
        for (h in store.hosts) {
            if (h.pin == null || hubs.containsKey(h.id)) continue
            val c = HubController(h) { pin -> store.setPin(h.id, pin) }
            hubs[h.id] = c
            launch { c.start() }
        }
    }
    DisposableEffect(Unit) {
        onDispose {
            val all = hubs.values.toList()
            // The composition's scope is cancelled on dispose: close on a scope of its own.
            CoroutineScope(Dispatchers.Default).launch { all.forEach { it.stop() } }
        }
    }

    // Reads each controller's phase/agents/problem (snapshot state), so this recomposes as any
    // host connects, fails or reports agents.
    val view: FleetView = fleetView(store.hosts.map { fleetInput(it, hubs[it.id]) })
    fun hostOf(id: String) = store.hosts.firstOrNull { it.id == id }
    fun open(c: FleetCard) {
        val h = hostOf(c.hostId) ?: return
        val hub = hubs[h.id] ?: return
        onAttach(h, hub.attachCommand(c.item.address))
    }

    Scaffold(topBar = {
        TopAppBar(title = { Text("Fleet") }, navigationIcon = { TextButton(onClick = onBack) { Text("Back") } })
    }) { pad ->
        LazyColumn(Modifier.padding(pad)) {
            item(key = "summary") {
                ListItem(
                    headlineContent = {
                        Text("${view.needsYouTotal} need you", Modifier.testTag("fleet-needs-you-count"),
                            color = if (view.needsYouTotal > 0u) Orange else Color.Unspecified)
                    },
                    supportingContent = { Text(summary(view)) },
                )
            }
            if (view.needsYou.isNotEmpty()) {
                item(key = "needs-header") { SectionHeader("Needs you", null) }
                items(view.needsYou, key = { "n/" + it.hostId + "/" + it.item.address }) { c -> FleetCardItem(c) { open(c) } }
                if (view.needsYouTotal > view.needsYou.size.toUInt()) item(key = "needs-more") {
                    Text("Showing ${view.needsYou.size} of ${view.needsYouTotal}", Modifier.padding(16.dp),
                        style = MaterialTheme.typography.bodySmall)
                }
            }
            view.hosts.forEach { s ->
                item(key = "h/" + s.id) {
                    SectionHeader(s.label, if (s.needsYou > 0u) "${s.needsYou} need you" else null)
                }
                when (s.state) {
                    FleetHostState.CONNECTING -> item(key = "c/" + s.id) { ListItem(headlineContent = { Text("Connecting…") }) }
                    FleetHostState.UNREACHABLE -> item(key = "u/" + s.id) {
                        val h = hostOf(s.id)
                        ListItem(
                            headlineContent = { Text(s.problem ?: "Unreachable", style = MaterialTheme.typography.bodySmall) },
                            trailingContent = {
                                val c = h?.let { hubs[it.id] }
                                if (c != null) TextButton(onClick = { scope.launch { c.start() } }) { Text("Retry") }
                            },
                        )
                    }
                    FleetHostState.LIVE -> {
                        s.problem?.let { p -> item(key = "p/" + s.id) { ListItem(headlineContent = { Text(p, color = Orange) }) } }
                        if (s.cards.isEmpty()) item(key = "e/" + s.id) {
                            ListItem(headlineContent = { Text(if (s.needsYou > 0u) "Nothing else running" else "No agents running") })
                        }
                        items(s.cards, key = { "a/" + it.hostId + "/" + it.item.address }) { c -> FleetCardItem(c) { open(c) } }
                        if (s.truncated) item(key = "t/" + s.id) {
                            Text("Showing ${s.cards.size} of ${s.total}", Modifier.padding(16.dp), style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
            }
            if (view.hosts.isEmpty()) item(key = "none") { ListItem(headlineContent = { Text("No saved hosts") }) }
        }
    }
}

private val Orange = Color(0xFFFFA500)

/** What the fleet core needs to know about one host's connection right now. */
private fun fleetInput(h: Host, c: HubController?): FleetHostInput {
    if (h.pin == null) {
        return FleetHostInput(h.id, h.name, FleetHostState.UNREACHABLE, "Open this host once to confirm its key", null)
    }
    if (c == null) return FleetHostInput(h.id, h.name, FleetHostState.CONNECTING, null, null)
    return when (val p = c.phase) {
        HubPhase.Connecting -> FleetHostInput(h.id, h.name, FleetHostState.CONNECTING, null, null)
        HubPhase.Live -> {
            c.agents // track hub events
            FleetHostInput(h.id, h.name, FleetHostState.LIVE, c.problem, c.hcHub)
        }
        is HubPhase.ConfirmPin -> FleetHostInput(h.id, h.name, FleetHostState.UNREACHABLE,
            "The host key changed or needs confirming: open the host", null)
        is HubPhase.NoHc -> FleetHostInput(h.id, h.name, FleetHostState.UNREACHABLE, "No herdr: ${p.why}", null)
        is HubPhase.Failed -> FleetHostInput(h.id, h.name, FleetHostState.UNREACHABLE, p.why, null)
    }
}

private fun summary(v: FleetView) = buildList {
    add("${v.live} live")
    if (v.connecting > 0u) add("${v.connecting} connecting")
    if (v.unreachable > 0u) add("${v.unreachable} unreachable")
}.joinToString(" · ")

@Composable
private fun SectionHeader(title: String, trailing: String?) {
    Row(Modifier.fillMaxWidth().padding(16.dp, 12.dp, 16.dp, 4.dp)) {
        Text(title, Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
        trailing?.let { Text(it, color = Orange, style = MaterialTheme.typography.labelLarge) }
    }
}

/** An agent card labelled with its host. */
@Composable
private fun FleetCardItem(c: FleetCard, onOpen: () -> Unit) {
    val i = c.item
    ListItem(
        leadingContent = { Box(Modifier.size(10.dp).background(fleetStateColor(i.state), CircleShape)) },
        headlineContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(i.name, Modifier.weight(1f, fill = false), maxLines = 1)
                i.machine?.let { Text("  $it", style = MaterialTheme.typography.labelSmall) }
            }
        },
        supportingContent = {
            Column {
                Text(fleetStatusLine(i), maxLines = 1)
                Text(c.hostLabel, color = Accent, style = MaterialTheme.typography.labelSmall)
            }
        },
        modifier = Modifier.clickable(onClick = onOpen),
    )
}

private fun fleetStatusLine(i: LayoutItem) = buildString {
    append(if (i.blocked) "blocked · ${i.blockedKind ?: "needs input"}" else i.state)
    i.message?.takeIf { it.isNotEmpty() }?.let { append(" · $it") }
}

private fun fleetStateColor(state: String) = when (state) {
    "blocked" -> Orange
    "working" -> Color(0xFF4CAF50)
    "error", "lost" -> Color.Red
    else -> Color.Gray
}
