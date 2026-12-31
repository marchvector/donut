import SwiftUI

/// Agents (#72): with a herdr-app layout on the host, nest-side's agents list: "Agents N · K need
/// you", sorted by priority (needs you, done, working, idle, then the latest change) or grouped by
/// space, each with its icon, title (space and tab), machine, age and status; helpers an agent
/// started (hc's `parent`) and agents nested under it by hand (`nest.parent`) under it, folded per
/// `helpers`; pinned agents first (a `herdr.pinned` label, shared with herdr-app). Tapping opens
/// the agent's terminal. Without a herdr-app layout, the host's own screen (Needs you, start agent,
/// layouts, focus, shell, files, forwards) as before.
struct AgentsModule: View {
    let ctx: ModuleContext

    var body: some View {
        // herdr-app's layout on the host (the capability probe's fact, kept from the last probe).
        if ctx.modules.facts?.herdrAppDoc == true {
            HerdrAgentsList(ctx: ctx)
        } else {
            HostScreen(host: ctx.host)
        }
    }
}

private struct HerdrAgentsList: View {
    let ctx: ModuleContext

    var body: some View {
        let c = HerdrController.of(ctx.host)
        let v = c.view(ctx)
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                header(v)
                HerdrNotice(view: v, controller: c, ctx: ctx).padding(.horizontal)
                ForEach(v?.groups ?? [], id: \.id) { g in
                    Text(g.count == UInt32(g.entries.count) ? g.title : "\(g.title) · \(g.count)")
                        .font(.footnote.weight(.semibold)).foregroundStyle(g.state == .blocked ? AnyShapeStyle(.orange) : AnyShapeStyle(Theme.dim))
                        .padding(.horizontal).padding(.top, 14).padding(.bottom, 4)
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("agents.group.\(g.title)")
                    // By group and position: one agent can be listed twice in a group (pinned, and
                    // nested under a pinned agent), and duplicate ids confuse SwiftUI's diffing. The
                    // group is part of the id because a LazyVStack flattens nested ForEachs: a bare
                    // offset repeats across groups, and the repeats drew as blank rows.
                    ForEach(Array(g.entries.enumerated()).map { ("\(g.id)#\($0.offset)", $0.element) }, id: \.0) { _, a in
                        AgentLine(ctx: ctx, agent: a, controller: c)
                    }
                }
                NavigationLink { HostScreen(host: ctx.host) } label: {
                    Label("Host tools", systemImage: "server.rack").font(.subheadline)
                }
                .padding().accessibilityIdentifier("agents.hostTools")
            }
        }
        .refreshable { c.refresh() }
        .task { await ctx.hub.startIfNeeded() }
        .accessibilityIdentifier("agents.list")
    }

    @ViewBuilder private func header(_ v: HerdrView?) -> some View {
        if let v, v.loaded {
            HStack(spacing: 4) {
                Text("Agents \(v.agents)").font(.headline)
                if v.needYou > 0 {
                    Text("· \(v.needYou) need\(v.needYou == 1 ? "s" : "") you").font(.headline).foregroundStyle(.orange)
                }
            }
            .padding(.horizontal).padding(.top, 10)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("agents.header")
        }
    }
}

private struct AgentLine: View {
    let ctx: ModuleContext
    let agent: HerdrAgent
    let controller: HerdrController

    var body: some View {
        HStack(spacing: 8) {
            NavigationLink {
                TerminalScreen(host: ctx.host, command: ctx.hub.attachCommand(agent.address))
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: icon).foregroundStyle(agent.kind == .agent ? AnyShapeStyle(Theme.accent) : AnyShapeStyle(Theme.dim))
                        .frame(width: 18)
                    VStack(alignment: .leading, spacing: 1) {
                        HStack(spacing: 4) {
                            Text(agent.title).font(.body).lineLimit(1).foregroundStyle(.primary)
                            if let m = agent.machine {
                                Text(m).font(.caption2).padding(.horizontal, 4).background(Theme.dim.opacity(0.15), in: Capsule())
                                    .foregroundStyle(.primary)
                            }
                        }
                        if let d = agent.detail {
                            Text(d).font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
                        }
                    }
                    Spacer(minLength: 4)
                    Text(Herdr.age(agent.sinceMs)).font(Theme.monoSmall).foregroundStyle(Theme.dim)
                    HerdrStatusDot(status: agent.shown)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .simultaneousGesture(TapGesture().onEnded { select() })
            .accessibilityElement(children: .combine)
            .accessibilityValue(Herdr.word(agent.shown))
            .accessibilityIdentifier("agents.row.\(agent.address)")
            if agent.helperCount > 0 {
                Button { controller.local { $0.setFold(address: agent.address, folded: !agent.folded) } } label: {
                    HStack(spacing: 2) {
                        Text("\(agent.helperCount)").font(.caption2)
                        Image(systemName: agent.folded ? "chevron.right" : "chevron.down").font(.caption2)
                    }
                }
                .buttonStyle(.borderless)
                .disabled(agent.forced)
                .accessibilityLabel(agent.folded ? "Show \(agent.helperCount) helpers" : "Hide helpers")
                .accessibilityIdentifier("agents.fold.\(agent.address)")
            }
            if agent.kind == .agent || agent.pinned {
                Button { controller.setPinned(agent.address, !agent.pinned) } label: {
                    Image(systemName: agent.pinned ? "pin.fill" : "pin").font(.caption)
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(agent.pinned ? "Unpin" : "Pin")
                .accessibilityIdentifier("agents.pin.\(agent.address)")
            }
        }
        .padding(.vertical, 7)
        .padding(.leading, 16 + CGFloat(agent.depth) * 18).padding(.trailing, 16)
    }

    private var icon: String {
        switch agent.kind {
        case .helper: agent.isAgent ? "arrow.turn.down.right" : "terminal"
        case .nested: "arrow.turn.down.right"
        case .agent: agent.isAgent ? "sparkle" : "terminal"
        }
    }

    /// Opening an agent selects where it lives, so Tabs and Panes follow (phone-local).
    private func select() {
        guard let s = agent.spaceId else { return }
        controller.local { p in
            if let t = agent.tabId {
                p.selectTab(space: s, tab: t)
                if let pane = agent.paneId { p.selectPane(tab: t, pane: pane) }
            } else {
                p.selectSpace(space: s)
            }
        }
    }
}
