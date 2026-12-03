package dev.donut

import java.text.NumberFormat
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import uniffi.donut_ffi.SpendAgent
import uniffi.donut_ffi.SpendSnapshot
import uniffi.donut_ffi.SpendTotals
import uniffi.donut_ffi.formatTokens
import java.util.TimeZone

/** herdr-teams token spend (spend.json): today and the last 7 days per company, team and agent. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SpendScreen(hub: HubController, onBack: () -> Unit) {
    var spend by remember { mutableStateOf<SpendSnapshot?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var companyId by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(hub) {
        val now = System.currentTimeMillis()
        val offset = TimeZone.getDefault().getOffset(now) / 60_000
        runCatching { hub.spend(now, offset) }.onSuccess { spend = it; error = null }.onFailure { error = describe(it) }
    }
    BackHandler { onBack() }

    Scaffold(topBar = { TopAppBar(title = { Text("Spend") }, navigationIcon = { TextButton(onClick = onBack) { Text("Back") } }) }) { pad ->
        val s = spend
        if (s == null) { Text(error ?: "Loading spend…", Modifier.padding(pad).padding(16.dp)); return@Scaffold }
        val company = s.companies.firstOrNull { it.id == companyId } ?: s.companies.firstOrNull()
        val teams = s.teams.filter { it.company == company?.id || it.company == null }
        val ids = teams.map { it.id }.toSet()
        LazyColumn(Modifier.padding(pad)) {
            if (!s.found) item {
                Text("herdr-teams hasn't recorded any spend on this host yet.", Modifier.padding(16.dp), color = Color.Gray)
            }
            if (s.companies.size > 1) item {
                Row(Modifier.padding(12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    s.companies.forEach { c -> FilterChip(selected = c.id == company?.id, onClick = { companyId = c.id }, label = { Text(c.name) }) }
                }
            }
            company?.let { c -> item { TotalsItem(c.name, c.totals, large = true) } }
            item { TotalsItem("All teams", s.total, large = company == null) }
            s.at?.let { at -> item { Text("Updated $at", Modifier.padding(16.dp, 0.dp), style = MaterialTheme.typography.bodySmall, color = Color.Gray) } }
            if (teams.isNotEmpty()) {
                item { Text("Teams", Modifier.padding(16.dp, 8.dp), style = MaterialTheme.typography.labelLarge) }
                items(teams, key = { "t-" + it.id }) { t ->
                    Box(Modifier.padding(start = (minOf(t.depth.toInt(), 6) * 14).dp)) { TotalsItem(t.id, t.subtree, large = false) }
                }
            }
            val agents = s.agents.filter { it.team in ids }
            if (agents.isNotEmpty()) {
                item { Text("Agents", Modifier.padding(16.dp, 8.dp), style = MaterialTheme.typography.labelLarge) }
                items(agents, key = { "a-" + it.id }) { AgentSpendItem(it) }
            }
        }
    }
}

@Composable
private fun TotalsItem(title: String, t: SpendTotals, large: Boolean) {
    ListItem(
        headlineContent = { Text(title, maxLines = 1, style = if (large) MaterialTheme.typography.titleMedium else MaterialTheme.typography.bodyLarge) },
        supportingContent = { if (t.remote > 0u) Text("${t.remote} remote not counted") },
        trailingContent = { Figures(t.today, t.week) },
    )
}

@Composable
private fun AgentSpendItem(a: SpendAgent) {
    ListItem(
        headlineContent = { Text(a.name, maxLines = 1) },
        supportingContent = { Text(a.team, maxLines = 1) },
        trailingContent = {
            when {
                a.remote -> Text("remote", color = Color.Gray)
                !a.known -> Text("—", color = Color.Gray)
                else -> Figures(a.today, a.week)
            }
        },
    )
}

@Composable
private fun Figures(today: ULong, week: ULong) {
    // Read out as whole numbers ("1,500 tokens today, 9,000 this week"), not "1.5k".
    val n = NumberFormat.getIntegerInstance()
    Column(Modifier.semantics(mergeDescendants = true) {
        contentDescription = "${n.format(today.toLong())} tokens today, ${n.format(week.toLong())} this week"
    }, horizontalAlignment = Alignment.End) {
        Text(formatTokens(today))
        Text("${formatTokens(week)} / 7d", style = MaterialTheme.typography.bodySmall, color = Color.Gray)
    }
}
