import SwiftUI

/// herdr-teams token spend (spend.json): today and the last 7 days per company, team and agent.
struct SpendScreen: View {
    let hub: HubController
    @State private var spend: SpendSnapshot?
    @State private var error: String?
    @AppStorage("donut.company") private var companyId = ""

    var body: some View {
        Group {
            if let spend {
                content(spend)
            } else if let error {
                ContentUnavailableView("No spend", systemImage: "chart.bar", description: Text(error))
            } else {
                ProgressView("Loading spend…")
            }
        }
        .navigationTitle("Spend")
        .navigationBarTitleDisplayMode(.inline)
        .task { await load() }
        .refreshable { await load() }
    }

    private func load() async {
        guard let h = hub.hub else { error = "Not connected"; return }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let offset = Int32(TimeZone.current.secondsFromGMT() / 60)
        do { spend = try await h.spend(nowMs: now, utcOffsetMinutes: offset); error = nil }
        catch { self.error = TerminalController.describe(error) }
    }

    @ViewBuilder private func content(_ s: SpendSnapshot) -> some View {
        let company = s.companies.first { $0.id == companyId } ?? s.companies.first
        List {
            if !s.found {
                Label("herdr-teams hasn't recorded any spend on this host yet.", systemImage: "info.circle")
                    .font(.footnote).foregroundStyle(Theme.dim)
            }
            if s.companies.count > 1 {
                Picker("Company", selection: Binding(get: { company?.id ?? "" }, set: { companyId = $0 })) {
                    ForEach(s.companies, id: \.id) { Text($0.name).tag($0.id) }
                }
                .pickerStyle(.segmented)
                .listRowBackground(Color.clear)
            }
            Section {
                if let company {
                    TotalsRow(title: company.name, totals: company.totals, large: true)
                }
                TotalsRow(title: "All teams", totals: s.total, large: company == nil)
            } footer: {
                if let at = s.at { Text("Updated \(at)") }
            }
            let teams = s.teams.filter { $0.company == company?.id || $0.company == nil }
            if !teams.isEmpty {
                Section("Teams") {
                    ForEach(teams, id: \.id) { t in
                        TotalsRow(title: t.id, totals: t.subtree, large: false)
                            .padding(.leading, CGFloat(min(t.depth, 6)) * 14)
                    }
                }
            }
            let ids = Set(teams.map(\.id))
            let agents = s.agents.filter { ids.contains($0.team) }
            if !agents.isEmpty {
                Section("Agents") { ForEach(agents, id: \.id) { AgentSpendRow(agent: $0) } }
            }
        }
    }
}

private struct TotalsRow: View {
    let title: String
    let totals: SpendTotals
    let large: Bool
    var body: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(large ? .headline : .body).lineLimit(1)
                if totals.remote > 0 {
                    Text("\(totals.remote) remote not counted").font(.caption).foregroundStyle(Theme.dim)
                }
            }
            Spacer()
            Figures(today: totals.today, week: totals.week)
        }
    }
}

private struct AgentSpendRow: View {
    let agent: SpendAgent
    var body: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(agent.name).lineLimit(1)
                Text(agent.team).font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
            }
            Spacer()
            if agent.remote {
                Text("remote").font(.caption).foregroundStyle(Theme.dim)
            } else if !agent.known {
                Text("—").foregroundStyle(Theme.dim).accessibilityLabel("no spend recorded")
            } else {
                Figures(today: agent.today, week: agent.week)
            }
        }
    }
}

/// "today · week" token counts.
private struct Figures: View {
    let today: UInt64
    let week: UInt64
    var body: some View {
        VStack(alignment: .trailing, spacing: 2) {
            Text(formatTokens(n: today)).monospacedDigit()
            Text("\(formatTokens(n: week)) / 7d").font(.caption).foregroundStyle(Theme.dim).monospacedDigit()
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(today) tokens today, \(week) this week")
    }
}
