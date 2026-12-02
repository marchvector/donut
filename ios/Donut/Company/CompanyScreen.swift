import SwiftUI

/// herdr-teams org: pick a company, see its departments and teams with rolled-up status,
/// drill into a team's members, tap one to attach to its terminal.
struct CompanyScreen: View {
    let hub: HubController
    let host: Host
    @AppStorage("donut.company") private var companyId = ""

    var body: some View {
        Group {
            if let org = hub.org {
                content(org)
            } else if let e = hub.orgError {
                ContentUnavailableView("No org", systemImage: "building.2", description: Text(e))
            } else {
                ProgressView("Loading org…")
            }
        }
        .navigationTitle("Company")
        .navigationBarTitleDisplayMode(.inline)
        .task { await hub.loadOrg() }
        .refreshable { await hub.loadOrg() }
    }

    @ViewBuilder private func content(_ org: OrgSnapshot) -> some View {
        let company = org.companies.first { $0.id == companyId } ?? org.companies.first
        List {
            if org.companies.count > 1 {
                Picker("Company", selection: Binding(get: { company?.id ?? "" }, set: { companyId = $0 })) {
                    ForEach(org.companies, id: \.id) { Text($0.name).tag($0.id) }
                }
                .pickerStyle(.segmented)
                .listRowBackground(Color.clear)
            }
            if let company, let root = org.teams.first(where: { $0.id == company.root }) {
                Section {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(company.name).font(.title2.bold())
                        Text("CEO: \(company.ceo ?? "you")").font(.subheadline).foregroundStyle(Theme.dim)
                        Counts(team: root, large: true)
                    }
                    .padding(.vertical, 4)
                }
                let blocked = org.members.filter { m in m.bucket == "blocked" && org.teams.first(where: { $0.id == m.team })?.company == company.id }
                if !blocked.isEmpty {
                    Section("Needs you") { ForEach(blocked, id: \.id) { MemberRow(member: $0, host: host, hub: hub) } }
                }
                Section("Teams") {
                    ForEach(org.teams.filter { $0.company == company.id }, id: \.id) { t in
                        NavigationLink { TeamScreen(team: t, org: org, host: host, hub: hub) } label: { TeamRow(team: t) }
                    }
                }
            }
            let loose = org.teams.filter { $0.company == nil }
            if !loose.isEmpty {
                Section("Unassigned") {
                    ForEach(loose, id: \.id) { t in
                        NavigationLink { TeamScreen(team: t, org: org, host: host, hub: hub) } label: { TeamRow(team: t) }
                    }
                }
            }
        }
    }
}

private struct TeamRow: View {
    let team: OrgTeam
    var body: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(team.id).font(team.depth == 0 ? .headline : .body)
                if let lead = team.lead { Text("lead: \(lead)").font(.caption).foregroundStyle(Theme.dim) }
            }
            Spacer()
            Counts(team: team, large: false)
        }
        .padding(.leading, CGFloat(team.depth) * 14)
    }
}

/// Coloured state counts; blocked first because that's what needs you.
struct Counts: View {
    let team: OrgTeam
    let large: Bool
    var body: some View {
        HStack(spacing: 6) {
            pill(team.blocked, .orange, "blocked")
            pill(team.working, .green, "working")
            pill(team.idle, .gray, "idle")
            pill(team.other, .purple, "other")
        }
        .font(large ? .subheadline : .caption2)
    }

    @ViewBuilder private func pill(_ n: UInt32, _ c: Color, _ label: String) -> some View {
        if n > 0 {
            Text(large ? "\(n) \(label)" : "\(n)")
                .padding(.horizontal, 6).padding(.vertical, 2)
                .background(c.opacity(0.25), in: .capsule).foregroundStyle(c)
                .accessibilityLabel("\(n) \(label)")
        }
    }
}

struct TeamScreen: View {
    let team: OrgTeam
    let org: OrgSnapshot
    let host: Host
    let hub: HubController

    var body: some View {
        List {
            if let about = team.about { Section { Text(about).foregroundStyle(Theme.dim) } }
            Section("Members") {
                let members = org.members.filter { $0.team == team.id }
                if members.isEmpty { Text("No members").foregroundStyle(Theme.dim) }
                ForEach(members, id: \.id) { MemberRow(member: $0, host: host, hub: hub) }
            }
            let kids = org.teams.filter { $0.parent == team.id }
            if !kids.isEmpty {
                Section("Teams below") {
                    ForEach(kids, id: \.id) { t in
                        NavigationLink { TeamScreen(team: t, org: org, host: host, hub: hub) } label: { TeamRow(team: t) }
                    }
                }
            }
        }
        .navigationTitle(team.id)
        .navigationBarTitleDisplayMode(.inline)
    }
}

private struct MemberRow: View {
    let member: OrgMember
    let host: Host
    let hub: HubController

    var body: some View {
        if let address = member.address, !member.remote {
            NavigationLink { TerminalScreen(host: host, command: hub.attachCommand(address)) } label: { label }
        } else {
            label
        }
    }

    private var label: some View {
        HStack(spacing: 10) {
            Circle().fill(color).frame(width: 9, height: 9)
            VStack(alignment: .leading, spacing: 2) {
                Text(member.name).lineLimit(1)
                Text([member.role, member.bucket, member.remote ? "remote" : nil, member.isStation ? "station" : nil]
                    .compactMap { $0 }.joined(separator: " · "))
                    .font(.caption).foregroundStyle(Theme.dim)
            }
        }
    }

    private var color: Color {
        switch member.bucket {
        case "blocked": .orange
        case "working": .green
        case "failed", "offline": .red
        case "leave", "staged", "starting": .purple
        default: .gray
        }
    }
}

/// Standalone entry (deep link): owns its own hub connection.
struct CompanyRoot: View {
    @Environment(HostStore.self) private var store
    let host: Host
    @State private var hub: HubController?

    var body: some View {
        Group {
            if let hub, hub.phase == .live { CompanyScreen(hub: hub, host: host) } else { ProgressView("Connecting…") }
        }
        .task {
            if hub == nil {
                let id = host.id
                hub = HubController(host: host) { [store] in store.setPin($0, for: id) }
                await hub?.start()
            }
        }
        .onDisappear { Task { await hub?.stop() } }
    }
}
