import SwiftUI
import Observation

/// One host's herdr-app view for the Spaces, Agents, Tabs and Panes modules (#72 #73): the core's
/// `HerdrFeed` on the host's hc feed (the layout docs, git info, nest file, the agents), plus the
/// phone-local choices (space colours, folds, the selected space / tab / pane, zoom) saved on this
/// device only. The layout itself is read-only from here: starting a tab and pinning an agent are
/// the only writes, both through hc.
@MainActor @Observable
final class HerdrController {
    /// Bumped whenever the feed or the phone-local choices change; views read it to redraw.
    private(set) var version = 0
    /// The last action's failure (pin, new tab), shown until the next one.
    var actionProblem: String?
    private(set) var starting = false

    @ObservationIgnored let hostId: UUID
    @ObservationIgnored let prefs: HerdrPrefs
    @ObservationIgnored private var feed: HerdrFeed?
    @ObservationIgnored private weak var feedHub: HcHub?
    /// The settings the modules last drew with (focus doesn't depend on them; the view needs some).
    @ObservationIgnored private var lastSettings: HerdrSettings?
    /// The focused terminal last handed to Files, Changes and Account.
    @ObservationIgnored private(set) var focused: String?

    /// One per host, shared by its four modules.
    private static var all: [UUID: HerdrController] = [:]
    static func of(_ host: Host) -> HerdrController {
        if let c = all[host.id] { return c }
        let c = HerdrController(hostId: host.id)
        all[host.id] = c
        return c
    }

    private init(hostId: UUID) {
        self.hostId = hostId
        prefs = HerdrPrefs(json: UserDefaults.standard.string(forKey: Self.key(hostId)))
        // Zoom is for this visit: a relaunch shouldn't jump straight into a terminal (Android's
        // zoom never outlives the screen either).
        prefs.setZoomed(zoomed: false)
    }

    private static func key(_ id: UUID) -> String { "herdr.local.\(id.uuidString)" }

    /// The modules' settings that shape the view (docs/MODULES.md).
    static func settings(_ modules: ModulesController) -> HerdrSettings {
        HerdrSettings(spaceTabs: modules.value("spaces", "space_tabs"), splitPanes: modules.value("tabs", "split_panes"),
                      sort: modules.value("agents", "sort"), helpers: modules.value("agents", "helpers"))
    }

    /// The view now, starting the feed on the host's hc connection (again after a reconnect).
    /// Nil until hc is connected.
    func view(_ ctx: ModuleContext) -> HerdrView? {
        _ = version
        // The hub's terminals (a pin is a label: it changes no agent row, only this).
        _ = ctx.hub.changes
        guard let hub = ctx.hub.hub else { return nil }
        if feed == nil || feedHub !== hub {
            feed?.stop()
            feed = hub.herdr(observer: HerdrObs(self))
            feedHub = hub
        }
        guard let feed else { return nil }
        let settings = Self.settings(ctx.modules)
        lastSettings = settings
        let v = feed.view(prefs: prefs, settings: settings)
        if v.prefsChanged { save() }
        if v.focused != focused {
            // Not while SwiftUI is drawing: the folder and the card are observed by other views.
            DispatchQueue.main.async { [weak self] in self?.syncFocus() }
        }
        return v
    }

    /// A phone-local change: saved here, never sent to the host.
    func local(_ change: (HerdrPrefs) -> Void) {
        change(prefs)
        save()
        version += 1
        syncFocus()
    }

    /// Hands the core's focused terminal (`HerdrView.focused`: the picked agent, else the
    /// selected pane's) to Files and Changes (`WorkingFolder`) and Account (`AccountController`),
    /// when it changed. A session tapped in Account's list, or a folder picked in Files, holds
    /// until the next pick here.
    func syncFocus() {
        guard let feed, let settings = lastSettings else { return }
        let now = feed.view(prefs: prefs, settings: settings).focused
        guard now != focused else { return }
        focused = now
        WorkingFolder.of(hostId).focused = now
        AccountController.of(hostId).focused = now
    }

    func refresh() { feed?.refresh() }

    func setPinned(_ address: String, _ pinned: Bool) {
        guard let feed else { return }
        actionProblem = nil
        Task {
            do { try await feed.setPinned(address: address, pinned: pinned) } catch { actionProblem = TerminalController.describe(error) }
        }
    }

    /// Starts a shell or an agent as a new tab of `space` and selects it (herdr-app adopts it
    /// into the layout; until then it shows as pending).
    func newTab(space: String, agent: Bool, prompt: String) async {
        guard let feed, !starting else { return }
        starting = true
        actionProblem = nil
        defer { starting = false }
        do {
            let t = try await feed.newTab(space: space, agent: agent, prompt: prompt)
            local { $0.selectTab(space: t.spaceId, tab: t.tabId) }
        } catch {
            actionProblem = TerminalController.describe(error)
        }
    }

    fileprivate func changed() {
        version += 1
        syncFocus()
    }

    private func save() {
        UserDefaults.standard.set(prefs.json(), forKey: Self.key(hostId))
    }
}

private final class HerdrObs: HerdrObserver, @unchecked Sendable {
    weak var owner: HerdrController?
    @MainActor init(_ o: HerdrController) { owner = o }
    func onHerdrChanged() { DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.changed() } } }
}

/// What the four modules share to draw herdr-app's state.
enum Herdr {
    static func color(_ name: String?) -> Color {
        switch name {
        case "cyan": .cyan
        case "yellow": .yellow
        case "blue": .blue
        case "magenta": .pink
        case "green": .green
        case "red": .red
        default: .gray
        }
    }

    static func word(_ s: HerdrStatus?) -> String {
        switch s {
        case .blocked: "needs you"
        case .done: "done"
        case .working: "working"
        case .idle: "idle"
        case nil: ""
        }
    }

    static func age(_ ms: UInt64?) -> String {
        guard let ms else { return "" }
        return herdrAge(sinceMs: ms, nowMs: UInt64(Date().timeIntervalSince1970 * 1000))
    }

    /// Why the view is empty, or nil when there is something to show.
    static func empty(_ v: HerdrView?) -> String? {
        guard let v else { return "Connecting to hc…" }
        if !v.loaded { return "Reading herdr-app's layout…" }
        if v.spaces.isEmpty { return "No herdr-app layout on this host." }
        return nil
    }
}

/// A status as a small coloured symbol (with its word for VoiceOver).
struct HerdrStatusDot: View {
    let status: HerdrStatus?

    var body: some View {
        Group {
            switch status {
            case .blocked: Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.orange)
            case .done: Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
            case .working: Image(systemName: "circle.dotted").foregroundStyle(.blue)
            case .idle: Image(systemName: "circle").foregroundStyle(Theme.dim)
            case nil: Image(systemName: "circle").foregroundStyle(.clear)
            }
        }
        .font(.caption)
        .accessibilityLabel(Herdr.word(status))
    }
}

/// The problem, still-loading or empty line the modules show above (or instead of) their rows.
/// With the module's context it also says why the host can't show it (greyed hint and Set up),
/// in place of a "Connecting to hc…" that would never end.
struct HerdrNotice: View {
    let view: HerdrView?
    let controller: HerdrController
    var ctx: ModuleContext? = nil

    var body: some View {
        if let ctx {
            ModuleAvailability(ctx: ctx)
        }
        if ctx?.status.state != .unavailable, let why = Herdr.empty(view) {
            Label(why, systemImage: view?.loaded == true ? "square.stack" : "hourglass")
                .font(.subheadline).foregroundStyle(Theme.dim)
                .accessibilityIdentifier("herdr.empty")
        }
        if let p = view?.problem {
            Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.orange)
                .accessibilityIdentifier("herdr.problem")
        }
        if let p = controller.actionProblem {
            Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.orange)
                .accessibilityIdentifier("herdr.actionProblem")
        }
    }
}
