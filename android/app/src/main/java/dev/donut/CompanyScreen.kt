package dev.donut

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import uniffi.donut_ffi.OrgMember
import uniffi.donut_ffi.OrgSnapshot
import uniffi.donut_ffi.OrgTeam

/** herdr-teams org: company picker, team tree with rolled-up status, members → attach. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CompanyScreen(hub: HubController, onAttach: (String) -> Unit, onBack: () -> Unit) {
    var org by remember { mutableStateOf<OrgSnapshot?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var companyId by remember { mutableStateOf<String?>(null) }
    var openTeam by remember { mutableStateOf<OrgTeam?>(null) }
    LaunchedEffect(hub.agents) { runCatching { hub.org() }.onSuccess { org = it; error = null }.onFailure { error = describe(it) } }
    BackHandler { if (openTeam != null) openTeam = null else onBack() }

    Scaffold(topBar = { TopAppBar(title = { Text(openTeam?.id ?: "Company") },
        navigationIcon = { TextButton(onClick = { if (openTeam != null) openTeam = null else onBack() }) { Text("Back") } }) }) { pad ->
        val o = org
        if (o == null) { Text(error ?: "Loading org…", Modifier.padding(pad).padding(16.dp)); return@Scaffold }
        val company = o.companies.firstOrNull { it.id == companyId } ?: o.companies.firstOrNull()
        LazyColumn(Modifier.padding(pad)) {
            val team = openTeam
            if (team != null) {
                items(o.members.filter { it.team == team.id }, key = { it.id }) { MemberItem(it, onAttach) }
                items(o.teams.filter { it.parent == team.id }, key = { it.id }) { t -> TeamItem(t) { openTeam = t } }
                return@LazyColumn
            }
            if (o.companies.size > 1) item {
                Row(Modifier.padding(12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    o.companies.forEach { c -> FilterChip(selected = c.id == company?.id, onClick = { companyId = c.id }, label = { Text(c.name) }) }
                }
            }
            if (company != null) {
                item {
                    Column(Modifier.padding(16.dp)) {
                        Text(company.name, style = MaterialTheme.typography.headlineSmall)
                        Text("CEO: ${company.ceo ?: "you"}", style = MaterialTheme.typography.bodyMedium)
                        o.teams.firstOrNull { it.id == company.root }?.let { Counts(it) }
                    }
                }
                val blocked = o.members.filter { m -> m.bucket == "blocked" && o.teams.firstOrNull { it.id == m.team }?.company == company.id }
                if (blocked.isNotEmpty()) {
                    item { Text("Needs you", Modifier.padding(16.dp, 8.dp), style = MaterialTheme.typography.labelLarge) }
                    items(blocked, key = { "b-" + it.id }) { MemberItem(it, onAttach) }
                }
                item { Text("Teams", Modifier.padding(16.dp, 8.dp), style = MaterialTheme.typography.labelLarge) }
                items(o.teams.filter { it.company == company.id }, key = { it.id }) { t -> TeamItem(t) { openTeam = t } }
            }
            val loose = o.teams.filter { it.company == null }
            if (loose.isNotEmpty()) {
                item { Text("Unassigned", Modifier.padding(16.dp, 8.dp), style = MaterialTheme.typography.labelLarge) }
                items(loose, key = { it.id }) { t -> TeamItem(t) { openTeam = t } }
            }
        }
    }
}

@Composable
private fun TeamItem(t: OrgTeam, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(t.id) },
        supportingContent = { t.lead?.let { Text("lead: $it") } },
        trailingContent = { Counts(t) },
        modifier = Modifier.clickable(onClick = onClick).padding(start = (t.depth.toInt() * 14).dp),
    )
}

@Composable
private fun Counts(t: OrgTeam) {
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        listOf(t.blocked to Color(0xFFFFA500), t.working to Color(0xFF4CAF50), t.idle to Color.Gray, t.other to Color(0xFFB388FF))
            .filter { it.first > 0u }
            .forEach { (n, c) ->
                Text("$n", Modifier.background(c.copy(alpha = 0.25f), RoundedCornerShape(50)).padding(horizontal = 8.dp, vertical = 2.dp), color = c)
            }
    }
}

@Composable
private fun MemberItem(m: OrgMember, onAttach: (String) -> Unit) {
    val color = when (m.bucket) { "blocked" -> Color(0xFFFFA500); "working" -> Color(0xFF4CAF50); "failed", "offline" -> Color.Red; "idle" -> Color.Gray; else -> Color(0xFFB388FF) }
    val canAttach = m.address != null && !m.remote
    ListItem(
        leadingContent = { Box(Modifier.size(10.dp).background(color, CircleShape)) },
        headlineContent = { Text(m.name) },
        supportingContent = { Text(listOfNotNull(m.role, m.bucket, if (m.remote) "remote" else null, if (m.isStation) "station" else null).joinToString(" · ")) },
        modifier = if (canAttach) Modifier.clickable { onAttach(m.address!!) } else Modifier,
    )
}
