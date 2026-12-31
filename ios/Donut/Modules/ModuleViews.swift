import SwiftUI

/// What every module view gets (#71): its host, its status there (on, ready / unavailable /
/// checking, the hint and the setup action), the host's modules (settings, availability) and the
/// host's live feed. A module keeps its own data and controller in its own folder
/// (`Modules/<Id>/`), made from this context; nothing else needs to change to replace it.
struct ModuleContext {
    let host: Host
    let status: ModuleStatus
    let modules: ModulesController
    /// The host's hc feed (shared with every screen of the host; may still be connecting).
    let hub: HubController
    /// Where the module is drawn: a phone tab or a large screen's column.
    let placement: Placement

    enum Placement { case phone, column }

    var id: String { status.id }
    /// One of this module's settings (its default until the person changes it).
    @MainActor func setting(_ key: String) -> String { modules.value(id, key) }
}

/// The one place a module id becomes a view. A slice that builds a module replaces its
/// `Modules/<Id>/<Id>Module.swift`; a new module adds a registry entry in the core and one line here.
struct ModuleView: View {
    let ctx: ModuleContext

    var body: some View {
        switch ctx.id {
        case "spaces": SpacesModule(ctx: ctx)
        case "agents": AgentsModule(ctx: ctx)
        case "tabs": TabsModule(ctx: ctx)
        case "panes": PanesModule(ctx: ctx)
        case "account": AccountModule(ctx: ctx)
        case "files": FilesModule(ctx: ctx)
        case "changes": ChangesModule(ctx: ctx)
        case "work-github": WorkGithubModule(ctx: ctx)
        case "work-jira": WorkJiraModule(ctx: ctx)
        case "setup": SetupModule(ctx: ctx)
        default: ModulePlaceholder(ctx: ctx, detail: "This version of donut doesn't know this module.")
        }
    }
}

/// A module that isn't built yet: its name, what it will show, and, when the host lacks what it
/// needs, why (greyed) with a Set up action where one exists.
struct ModulePlaceholder<Extra: View>: View {
    let ctx: ModuleContext
    let detail: String
    @ViewBuilder var extra: () -> Extra

    init(ctx: ModuleContext, detail: String, @ViewBuilder extra: @escaping () -> Extra = { EmptyView() }) {
        self.ctx = ctx
        self.detail = detail
        self.extra = extra
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(ctx.status.title).font(.headline)
                .foregroundStyle(ctx.status.available ? AnyShapeStyle(.primary) : AnyShapeStyle(Theme.dim))
            Text("\(ctx.status.title) module (placeholder)").font(.caption).foregroundStyle(Theme.dim)
                .accessibilityIdentifier("module.placeholder.\(ctx.id)")
            Text(detail).font(.subheadline).foregroundStyle(Theme.dim)
            ModuleAvailability(ctx: ctx)
            extra()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .accessibilityElement(children: .contain)
    }
}

/// A module's hint (unavailable or still checking) and its Set up action, if any.
struct ModuleAvailability: View {
    let ctx: ModuleContext

    var body: some View {
        if let hint = ctx.status.hint, ctx.status.state != .ready {
            Label(hint, systemImage: ctx.status.state == .checking ? "hourglass" : "exclamationmark.triangle")
                .font(.footnote).foregroundStyle(ctx.status.state == .checking ? AnyShapeStyle(Theme.dim) : AnyShapeStyle(.orange))
                // One element that reads the hint: without it the identifier landed on the icon,
                // and VoiceOver and the tests read "Warning" instead of why.
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(hint)
                .accessibilityIdentifier("module.hint.\(ctx.id)")
            if let action = ctx.status.setupAction {
                NavigationLink {
                    SetupModule(ctx: ctx, action: action)
                } label: {
                    Label("Set up", systemImage: "wrench.and.screwdriver")
                }
                .accessibilityIdentifier("module.setup.\(ctx.id)")
            }
        }
    }
}

extension ModuleStatus: Identifiable {}

/// The SF Symbol for a module or a phone tab.
enum ModuleIcon {
    static func of(_ id: String) -> String {
        switch id {
        case "spaces": "square.stack"
        case "agents": "person.2"
        case "tabs": "rectangle.topthird.inset.filled"
        case "panes": "rectangle.split.2x1"
        case "account": "person.crop.circle"
        case "files": "folder"
        case "changes": "plusminus"
        case "work-github": "arrow.triangle.pull"
        case "work-jira": "checklist"
        case "setup": "wrench.and.screwdriver"
        default: "puzzlepiece"
        }
    }

    static func of(_ tab: PhoneTab) -> String {
        switch tab {
        case .spaces: "square.stack"
        case .agents: "person.2"
        case .work: "briefcase"
        case .more: "ellipsis.circle"
        }
    }
}

extension PhoneTab {
    /// The stable name UI tests and saved state use.
    var key: String {
        switch self {
        case .spaces: "spaces"
        case .agents: "agents"
        case .work: "work"
        case .more: "more"
        }
    }
}
