import SwiftUI

/// Account (#74): main-plus's Claude account card, from the host's cswap. The card shows the
/// focused session's account (`account_card = session`, when a focused terminal runs a Claude
/// session cswap can place) or the host's default login (`local`), with its 5-hour and 7-day
/// limits. Tapping it opens every account with every limit, its resets and pace, the sessions on
/// it, and Make default (`cswap switch`, after a confirm). On a phone the card and the accounts
/// fill the page. Data comes from `AccountController`, polled every minute while on screen.
struct AccountModule: View {
    let ctx: ModuleContext
    @State private var showingAll = false

    private var controller: AccountController { AccountController.of(ctx.host.id) }

    var body: some View {
        Group {
            if ctx.status.available {
                live
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    Text("CLAUDE ACCOUNT").font(.caption2.weight(.semibold)).foregroundStyle(Theme.dim)
                    ModuleAvailability(ctx: ctx)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding()
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("account.unavailable")
            }
        }
    }

    @ViewBuilder private var live: some View {
        let c = controller
        let card = c.card(mode: ctx.setting("account_card"))
        VStack(alignment: .leading, spacing: 14) {
            Button { if ctx.placement == .column { showingAll = true } } label: {
                AccountCardView(card: card, loading: c.loading, problem: c.problem, agentName: agentName) {
                    Task { if let s = ctx.modules.session { await c.refresh(s) } }
                }
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("account.card")
            if ctx.placement == .phone, let accounts = c.accounts {
                AccountsList(accounts: accounts, controller: c, host: ctx.host, session: { ctx.modules.session }, agentName: agentName)
            }
        }
        .padding(ctx.placement == .phone ? 16 : 0)
        .onAppear { c.appeared { ctx.modules.session } }
        .onDisappear { c.disappeared() }
        .sheet(isPresented: $showingAll) {
            NavigationStack {
                ScrollView {
                    if let accounts = c.accounts {
                        AccountsList(accounts: accounts, controller: c, host: ctx.host, session: { ctx.modules.session }, agentName: agentName,
                                     onSession: { showingAll = false })
                            .padding()
                    } else {
                        ProgressView().padding()
                    }
                }
                .navigationTitle("Claude accounts")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) { Button("Done") { showingAll = false } }
                }
            }
            .accessibilityIdentifier("account.sheet")
        }
    }

    /// A session's terminal, for people: the agent's name, else its address.
    private func agentName(_ address: String) -> String {
        ctx.hub.agents.first { $0.address == address }?.name ?? address
    }
}

/// The card: whose account, its number, name, plan, and the two limits.
struct AccountCardView: View {
    let card: AccountCard?
    let loading: Bool
    let problem: String?
    let agentName: (String) -> String
    let refresh: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(title.uppercased()).font(.caption2.weight(.semibold)).foregroundStyle(Theme.dim).lineLimit(1)
                    .accessibilityIdentifier("account.title")
                Spacer(minLength: 4)
                if let card, card.total > 1 {
                    Text("\(card.total) accounts").font(.caption2).foregroundStyle(Theme.dim)
                }
                Button(action: refresh) {
                    if loading { ProgressView().controlSize(.mini) } else { Image(systemName: "arrow.clockwise") }
                }
                .buttonStyle(.borderless)
                .font(.caption)
                .accessibilityLabel("Check usage now")
                .accessibilityIdentifier("account.refresh")
            }
            if let acc = card?.account {
                HStack(spacing: 8) {
                    AccountBadge(account: acc)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(acc.label).font(.subheadline.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                            .accessibilityIdentifier("account.label")
                        if let note = card?.note {
                            Text(note).font(.caption2).foregroundStyle(Theme.dim).lineLimit(1)
                                .accessibilityIdentifier("account.note")
                        } else if let s = card?.session {
                            Text(agentName(s)).font(.caption2).foregroundStyle(Theme.dim).lineLimit(1)
                        }
                    }
                    Spacer(minLength: 0)
                    if let plan = acc.planLabel { AccountTag(text: plan) }
                    if !acc.usageOk { AccountTag(text: acc.usageStatus, color: .red) }
                }
                UsageMeter(id: "5h", label: "5h limit", usage: acc.fiveHour, compact: true)
                UsageMeter(id: "7d", label: "7d limit", usage: acc.sevenDay, compact: true)
            } else if let empty = card?.empty {
                Text(empty).font(.footnote).foregroundStyle(Theme.dim).accessibilityIdentifier("account.empty")
            } else if problem == nil {
                Text("Loading…").font(.footnote).foregroundStyle(Theme.dim)
            }
            if let problem {
                Label(problem, systemImage: "exclamationmark.triangle").font(.caption2).foregroundStyle(.orange).lineLimit(2)
                    .accessibilityIdentifier("account.problem")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color.secondary.opacity(0.08)))
        .contentShape(Rectangle())
        .accessibilityElement(children: .contain)
    }

    private var title: String { card?.title ?? "Claude account" }
}

/// Every account on the host: limits, resets, pace, the sessions on it, and Make default.
struct AccountsList: View {
    let accounts: ClaudeAccounts
    let controller: AccountController
    let host: Host
    let session: @MainActor () -> SshSession?
    let agentName: (String) -> String
    var onSession: () -> Void = {}
    @State private var confirming: ClaudeAccount?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let p = controller.switchProblem {
                Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.red)
                    .accessibilityIdentifier("account.switchError")
            }
            if accounts.accounts.isEmpty {
                Text(accounts.cswap ? "No accounts. Run cswap add on the host." : "cswap isn't installed on this host.")
                    .font(.footnote).foregroundStyle(Theme.dim)
            }
            ForEach(accounts.accounts, id: \.number) { acc in
                row(acc)
            }
            Text("“Make default” switches this host's default login. Sessions started with cswap run keep theirs.")
                .font(.caption2).foregroundStyle(Theme.dim)
        }
        .confirmationDialog(confirming.map { "Make \($0.label) the default on \(host.name)?" } ?? "",
                            isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }),
                            titleVisibility: .visible, presenting: confirming) { acc in
            Button("Make default") {
                Task { if let s = session() { await controller.switchTo(acc.number, on: s) } }
            }
            .accessibilityIdentifier("account.confirmSwitch")
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("New Claude sessions on this host use it. Sessions started with cswap run keep theirs.")
        }
    }

    private func row(_ acc: ClaudeAccount) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                AccountBadge(account: acc, size: 26)
                VStack(alignment: .leading, spacing: 1) {
                    Text(acc.label).font(.subheadline.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                    if acc.label != acc.email, let email = acc.email {
                        Text(email).font(.caption2).foregroundStyle(Theme.dim).lineLimit(1).truncationMode(.middle)
                    }
                }
                Spacer(minLength: 0)
                if let plan = acc.planLabel { AccountTag(text: plan, color: Theme.accent) }
                if let p = acc.planProblem { AccountTag(text: p, color: .red) }
                if acc.disabled { AccountTag(text: "disabled") }
                if !acc.usageOk { AccountTag(text: acc.usageStatus, color: .red) }
            }
            HStack {
                if acc.active {
                    Label("Default", systemImage: "checkmark").font(.caption.weight(.semibold)).foregroundStyle(Theme.accent)
                        .accessibilityIdentifier("account.default.\(acc.number)")
                } else if controller.switching == acc.number {
                    ProgressView().controlSize(.small)
                    Text("Switching…").font(.caption).foregroundStyle(Theme.dim)
                } else {
                    Button("Make default") { confirming = acc }
                        .buttonStyle(.bordered).controlSize(.small)
                        .disabled(controller.switching != nil)
                        .accessibilityIdentifier("account.makeDefault.\(acc.number)")
                }
                Spacer()
            }
            if acc.fiveHour == nil && acc.sevenDay == nil && acc.scoped.isEmpty {
                Text("No usage reported yet.").font(.caption).foregroundStyle(Theme.dim)
            }
            if acc.usageIsLastGood {
                Text("Showing the last good reading.").font(.caption2).foregroundStyle(.orange)
            }
            if let u = acc.fiveHour { UsageMeter(id: "\(acc.number).5h", label: u.label, usage: u, compact: false) }
            if let u = acc.sevenDay { UsageMeter(id: "\(acc.number).7d", label: u.label, usage: u, compact: false) }
            ForEach(Array(acc.scoped.enumerated()), id: \.offset) { i, u in
                UsageMeter(id: "\(acc.number).s\(i)", label: u.label, usage: u, compact: false)
            }
            if !acc.sessions.isEmpty {
                Text("SESSIONS · \(acc.sessions.count)").font(.caption2.weight(.semibold)).foregroundStyle(Theme.dim)
                FlowRow(acc.sessions, id: \.address) { s in
                    Button {
                        controller.focused = s.address
                        onSession()
                    } label: {
                        HStack(spacing: 4) {
                            Text(s.name.isEmpty ? agentName(s.address) : "\(agentName(s.address)) · \(s.name)").font(.caption).lineLimit(1)
                            if s.pinned { Text("pinned").font(.caption2).foregroundStyle(Theme.accent) }
                        }
                        .padding(.horizontal, 7).padding(.vertical, 3)
                        .background(Capsule().fill(Color.secondary.opacity(0.15)))
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint("Show this session's account on the card")
                    .accessibilityIdentifier("account.session.\(s.address)")
                }
            }
            HStack {
                if let note = acc.loginNote {
                    Text(note).foregroundStyle(acc.loginExpiring ? AnyShapeStyle(.orange) : AnyShapeStyle(Theme.dim))
                }
                Spacer()
                if let read = acc.usageRead { Text(read).foregroundStyle(Theme.dim) }
            }
            .font(.caption2)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 10).strokeBorder(acc.active ? Theme.accent : Color.secondary.opacity(0.3)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("account.row.\(acc.number)")
    }
}

/// One limit: label, percent, a bar (with a tick where steady use would be), reset and pace.
struct UsageMeter: View {
    let id: String
    let label: String
    let usage: ClaudeUsage?
    let compact: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 6) {
                Text(label).foregroundStyle(compact ? AnyShapeStyle(Theme.dim) : AnyShapeStyle(.primary))
                Spacer(minLength: 4)
                if !compact, let p = usage?.paceText { Text(p).foregroundStyle(paceColor) }
                Text(usage.map { "\($0.pct)%" } ?? "—").fontWeight(.semibold).foregroundStyle(usage.map { Self.color($0.level) } ?? Theme.dim)
                if compact, let u = usage, !u.resetsIn.isEmpty {
                    Text("resets in \(u.resetsIn)").foregroundStyle(Theme.dim)
                }
            }
            .font(compact ? .caption2 : .caption)
            GeometryReader { g in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color.secondary.opacity(0.2))
                    Capsule().fill(usage.map { Self.color($0.level) } ?? .clear)
                        .frame(width: g.size.width * CGFloat(usage?.pct ?? 0) / 100)
                    if !compact, let e = usage?.expectedPct, e > 0, e < 100 {
                        Rectangle().fill(.primary.opacity(0.7)).frame(width: 2, height: 10)
                            .offset(x: g.size.width * CGFloat(e) / 100 - 1)
                    }
                }
            }
            .frame(height: compact ? 4 : 6)
            if !compact {
                HStack {
                    Text(resetText).foregroundStyle(Theme.dim)
                    Spacer()
                    if let e = usage?.expectedPct { Text("steady use would be \(Int(e.rounded()))%").foregroundStyle(Theme.dim) }
                }
                .font(.caption2)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("account.meter.\(id)")
    }

    private var resetText: String {
        guard let u = usage, !u.resetsIn.isEmpty else { return "no reset reported" }
        return "resets in \(u.resetsIn)" + (u.clock.map { " · \($0)" } ?? "")
    }

    private var paceColor: Color {
        switch usage?.pace {
        case .usedUp: .red
        case .runsOut: .orange
        case .aheadOfPace: .yellow
        default: .green
        }
    }

    static func color(_ l: UsageLevel) -> Color {
        switch l {
        case .low: .green
        case .medium: .yellow
        case .high: .orange
        case .critical: .red
        }
    }
}

struct AccountBadge: View {
    let account: ClaudeAccount
    var size: CGFloat = 22

    var body: some View {
        Text("\(account.number)")
            .font(.system(size: size * 0.5, weight: .semibold))
            .foregroundStyle(account.active ? Color.white : Theme.dim)
            .frame(width: size, height: size)
            .background(Circle().fill(account.active ? Theme.selection : Color.secondary.opacity(0.2)))
            .accessibilityLabel("Account \(account.number)\(account.active ? ", the default" : "")")
    }
}

struct AccountTag: View {
    let text: String
    var color: Color = .secondary

    var body: some View {
        Text(text).font(.caption2.weight(.semibold)).foregroundStyle(color)
            .padding(.horizontal, 5).padding(.vertical, 1)
            .background(RoundedRectangle(cornerRadius: 4).fill(color.opacity(0.15)))
            .lineLimit(1)
    }
}

/// Chips that wrap onto new lines.
struct FlowRow<Item, ID: Hashable, Content: View>: View {
    let items: [Item]
    let id: KeyPath<Item, ID>
    let content: (Item) -> Content

    init(_ items: [Item], id: KeyPath<Item, ID>, @ViewBuilder content: @escaping (Item) -> Content) {
        self.items = items
        self.id = id
        self.content = content
    }

    var body: some View {
        FlowLayout(spacing: 4) {
            ForEach(items, id: id) { content($0) }
        }
    }
}

struct FlowLayout: Layout {
    var spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, row: CGFloat = 0, widest: CGFloat = 0
        for v in subviews {
            let s = v.sizeThatFits(.unspecified)
            if x > 0 && x + s.width > width { y += row + spacing; x = 0; row = 0 }
            x += s.width + spacing
            row = max(row, s.height)
            widest = max(widest, x - spacing)
        }
        return CGSize(width: min(widest, width), height: y + row)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, row: CGFloat = 0
        for v in subviews {
            let s = v.sizeThatFits(.unspecified)
            if x > bounds.minX && x + s.width > bounds.maxX { y += row + spacing; x = bounds.minX; row = 0 }
            v.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(s))
            x += s.width + spacing
            row = max(row, s.height)
        }
    }
}
