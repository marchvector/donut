import SwiftUI

/// Every saved host at once (#6): one combined Needs-you section on top, then each host's agents.
/// Hosts connect in parallel through the shared `HostConnections`, so a slow or unreachable host
/// is just a section saying so while the others fill in. Only hosts whose key is already pinned
/// connect from here: the fleet never starts a first connection.
struct FleetScreen: View {
    @Environment(HostStore.self) private var store
    @Environment(HostConnections.self) private var connections
    @State private var hubs: [UUID: HubController] = [:]

    private var view: FleetView {
        // Reads each controller's observable phase/agents/problem, so the body re-renders as any
        // host connects, fails or reports agents.
        fleetView(hosts: store.hosts.map(input))
    }

    var body: some View {
        let v = view
        List {
            Section {
                HStack {
                    Label("\(v.needsYouTotal) need you", systemImage: "bell.badge")
                        .foregroundStyle(v.needsYouTotal > 0 ? .orange : Theme.dim)
                        // One element that says the count: on an iPhone SE the icon surfaced on
                        // its own, so VoiceOver (and the UI test) got "Bell With A Notification Badge".
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel("\(v.needsYouTotal) need you")
                        .accessibilityIdentifier("fleet-needs-you-count")
                    Spacer()
                    Text(summary(v)).font(.caption).foregroundStyle(Theme.dim)
                }
            }
            if !v.needsYou.isEmpty {
                Section("Needs you") {
                    ForEach(v.needsYou, id: \.key) { card($0) }
                    if v.needsYouTotal > UInt32(v.needsYou.count) {
                        Text("Showing \(v.needsYou.count) of \(v.needsYouTotal)").font(.footnote).foregroundStyle(Theme.dim)
                    }
                }
            }
            ForEach(v.hosts, id: \.id) { s in
                Section {
                    switch s.state {
                    case .connecting:
                        HStack { ProgressView(); Text("Connecting…").foregroundStyle(Theme.dim) }
                    case .unreachable:
                        VStack(alignment: .leading, spacing: 4) {
                            Text(s.problem ?? "Unreachable").font(.footnote).foregroundStyle(Theme.dim)
                            if let h = host(s.id), h.pin != nil {
                                Button("Retry") { Task { await hubs[h.id]?.start() } }.font(.footnote)
                            }
                        }
                    case .live:
                        if let p = s.problem {
                            Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.orange)
                        }
                        if s.cards.isEmpty {
                            Text(s.needsYou > 0 ? "Nothing else running" : "No agents running").foregroundStyle(Theme.dim)
                        }
                        ForEach(s.cards, id: \.key) { card($0) }
                        if s.truncated { Text("Showing \(s.cards.count) of \(s.total)").font(.footnote).foregroundStyle(Theme.dim) }
                    }
                } header: {
                    HStack {
                        if let h = host(s.id) {
                            NavigationLink(value: Route.host(h.id)) { Text(s.label) }
                        } else {
                            Text(s.label)
                        }
                        Spacer()
                        if s.needsYou > 0 { Text("\(s.needsYou) need you").foregroundStyle(.orange) }
                    }
                }
            }
            if v.hosts.isEmpty { Text("No saved hosts").foregroundStyle(Theme.dim) }
        }
        .navigationTitle("Fleet")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await retryFailed() }
        .task(id: store.hosts.map(\.id)) { await connectAll() }
    }

    private func card(_ c: FleetCard) -> some View {
        Group {
            if let h = host(c.hostId), let hub = hubs[h.id] {
                NavigationLink { TerminalScreen(host: h, command: hub.attachCommand(c.item.address)) } label: {
                    cardBody(c, hub)
                }
            }
        }
    }

    private func cardBody(_ c: FleetCard, _ hub: HubController) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            LayoutCardView(hub: hub, item: c.item, card: .status, tailLines: 1)
            // Every card says which host it is on, Needs-you cards especially.
            Label(c.hostLabel, systemImage: "desktopcomputer").font(.caption2).foregroundStyle(Theme.accent)
                .accessibilityIdentifier("fleet-card-host")
        }
    }

    private func host(_ id: String) -> Host? { store.hosts.first { $0.id.uuidString == id } }

    private func input(_ h: Host) -> FleetHostInput {
        let id = h.id.uuidString
        guard h.pin != nil else {
            return FleetHostInput(id: id, label: h.name, state: .unreachable,
                                  problem: "Open this host once to confirm its key", hub: nil)
        }
        guard let c = hubs[h.id] else { return FleetHostInput(id: id, label: h.name, state: .connecting, problem: nil, hub: nil) }
        switch c.phase {
        case .connecting:
            return FleetHostInput(id: id, label: h.name, state: .connecting, problem: nil, hub: nil)
        case .live:
            _ = c.agents // track hub events
            return FleetHostInput(id: id, label: h.name, state: .live, problem: c.problem, hub: c.hub)
        case .confirmPin:
            return FleetHostInput(id: id, label: h.name, state: .unreachable, problem: "The host key changed or needs confirming: open the host", hub: nil)
        case .noHc(let why):
            return FleetHostInput(id: id, label: h.name, state: .unreachable, problem: "No herdr: \(why)", hub: nil)
        case .failed(let why):
            return FleetHostInput(id: id, label: h.name, state: .unreachable, problem: why, hub: nil)
        }
    }

    /// Start every pinned host at once; each finishes (or fails) on its own.
    private func connectAll() async {
        let pinned = store.hosts.filter { $0.pin != nil }
        for h in pinned where hubs[h.id] == nil { hubs[h.id] = connections.hub(for: h, store: store) }
        await withTaskGroup(of: Void.self) { group in
            for h in pinned {
                guard let c = hubs[h.id] else { continue }
                group.addTask { @MainActor in await c.startIfNeeded() }
            }
        }
    }

    private func retryFailed() async {
        await withTaskGroup(of: Void.self) { group in
            for (_, c) in hubs {
                switch c.phase {
                case .failed, .noHc: group.addTask { @MainActor in await c.start() }
                default: break
                }
            }
        }
    }

    private func summary(_ v: FleetView) -> String {
        var parts = ["\(v.live) live"]
        if v.connecting > 0 { parts.append("\(v.connecting) connecting") }
        if v.unreachable > 0 { parts.append("\(v.unreachable) unreachable") }
        return parts.joined(separator: " · ")
    }
}

extension FleetCard {
    /// Addresses repeat across hosts (`t1` on each), so a card's identity includes its host.
    var key: String { "\(hostId)|\(item.address)" }
}
