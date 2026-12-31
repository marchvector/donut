import SwiftUI

/// A host's screen, driven by its modules (#71, docs/MODULES.md). Where each module goes comes
/// from the core (`HostModules.shell()`), so iOS and Android place them alike:
///
/// - iPhone: a bottom bar, Spaces · Agents · Work · More, each tab only while it holds a module
///   that is on (More always: it also holds the host's tools and Settings → Modules).
/// - iPad: herdr-app's main-plus in three columns: the sidebar (spaces, agents, the account
///   card), the centre (tab strip and terminal pane, with Files or Changes beside it), and the
///   Work panel on the right.
///
/// The older host screen stays one tap away (Agents' Host tools, More → Host tools), so everything
/// it reached (shell, files, forwards, layouts, focus, chat, start agent) still is.
struct HostShell: View {
    @Environment(HostStore.self) private var store
    @Environment(HostConnections.self) private var connections
    @Environment(\.horizontalSizeClass) private var sizeClass
    let host: Host
    @State private var tab: PhoneTab?
    /// The host's feed, shared with every screen of the host (made in `task`, not while drawing).
    @State private var hub: HubController?

    /// The stored copy (picks up a pin trusted meanwhile).
    private var current: Host { store.hosts.first { $0.id == host.id } ?? host }

    var body: some View {
        // Not observed in HostConnections, so asking for it while drawing is fine.
        let modules = connections.modules(for: current, store: store)
        Group {
            if let hub {
                if sizeClass == .regular {
                    WideShell(host: current, modules: modules, hub: hub)
                } else {
                    PhoneShell(host: current, modules: modules, hub: hub, tab: $tab)
                }
            } else {
                Color.clear
            }
        }
        .navigationTitle(current.name)
        .task {
            if hub == nil { hub = connections.hub(for: current, store: store) }
            await hub?.startIfNeeded()
        }
    }
}

// MARK: - iPhone

struct PhoneShell: View {
    let host: Host
    let modules: ModulesController
    let hub: HubController
    @Binding var tab: PhoneTab?

    var body: some View {
        let plan = modules.shell
        let shown = plan.phoneTabs.first { $0.tab == tab } ?? plan.phoneTabs.first { $0.tab == plan.defaultTab } ?? plan.phoneTabs[0]
        content(shown)
            .safeAreaInset(edge: .bottom, spacing: 0) { bar(plan, selected: shown.tab) }
    }

    @ViewBuilder
    private func content(_ t: ShellTab) -> some View {
        switch t.tab {
        case .more: MoreList(host: host, modules: modules, hub: hub, entries: t.modules)
        default: TabModules(host: host, modules: modules, hub: hub, entries: t.modules, placement: .phone).id(t.tab)
        }
    }

    private func bar(_ plan: ModuleShell, selected: PhoneTab) -> some View {
        HStack(spacing: 0) {
            ForEach(plan.phoneTabs, id: \.tab) { t in
                // A tab whose every module is unavailable is greyed (it still opens, to say why).
                let usable = t.tab == .more || t.modules.contains { $0.state != .unavailable }
                Button { tab = t.tab } label: {
                    VStack(spacing: 2) {
                        Image(systemName: ModuleIcon.of(t.tab)).font(.system(size: 18))
                        Text(t.title).font(.caption2)
                    }
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .contentShape(Rectangle())
                    .foregroundStyle(t.tab == selected ? AnyShapeStyle(Theme.accent) : usable ? AnyShapeStyle(.primary) : AnyShapeStyle(Theme.dim))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("shell.tab.\(t.tab.key)")
                .accessibilityLabel(t.title)
                .accessibilityAddTraits(t.tab == selected ? .isSelected : [])
                .accessibilityHint(usable ? "" : "Not available on this host")
            }
        }
        .padding(.top, 4)
        .background(.bar)
        .overlay(alignment: .top) { Divider() }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("shell.bar")
    }
}

/// A tab's modules: one fills the tab; several get a segmented switch at the top (Spaces · Tabs ·
/// Panes, GitHub · Jira). The choice is per host and tab.
struct TabModules: View {
    let host: Host
    let modules: ModulesController
    let hub: HubController
    let entries: [ModuleStatus]
    let placement: ModuleContext.Placement
    @State private var picked: String?

    var body: some View {
        let shown = entries.first { $0.id == picked } ?? entries.first
        VStack(spacing: 0) {
            if entries.count > 1 {
                Picker("Module", selection: Binding(get: { shown?.id ?? "" }, set: { picked = $0 })) {
                    ForEach(entries) { s in Text(s.title).tag(s.id) }
                }
                .pickerStyle(.segmented)
                .padding(.horizontal).padding(.vertical, 6)
                .accessibilityIdentifier("shell.picker")
            }
            if let shown {
                ModuleView(ctx: ModuleContext(host: host, status: shown, modules: modules, hub: hub, placement: placement))
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            }
        }
    }
}

/// The phone's More tab: its modules (greyed with their hint when the host lacks something),
/// the host's own tools, and Settings.
struct MoreList: View {
    let host: Host
    let modules: ModulesController
    let hub: HubController
    let entries: [ModuleStatus]

    var body: some View {
        List {
            if !entries.isEmpty {
                Section {
                    ForEach(entries) { s in
                        NavigationLink {
                            ScrollView { ModuleView(ctx: ModuleContext(host: host, status: s, modules: modules, hub: hub, placement: .phone)) }
                                .navigationTitle(s.title)
                        } label: { ModuleRow(status: s) }
                        .accessibilityIdentifier("more.\(s.id)")
                    }
                }
            }
            Section("Host") {
                NavigationLink { TerminalScreen(host: host, command: nil) } label: { Label("Shell", systemImage: "terminal") }
                NavigationLink { HostScreen(host: host) } label: { Label("Host tools", systemImage: "server.rack") }
                    .accessibilityIdentifier("more.host")
                NavigationLink { ForwardsScreen(host: host) } label: {
                    Label("Port forwards", systemImage: "point.3.connected.trianglepath.dotted")
                }
            }
            Section("Settings") {
                NavigationLink { ModulesScreen(host: host, modules: modules, hub: hub) } label: {
                    Label("Modules", systemImage: "puzzlepiece.extension")
                }
                .accessibilityIdentifier("more.modules")
            }
        }
        .navigationTitle(host.name)
    }
}

/// A module's name and icon, greyed with its hint when it can't work on this host.
struct ModuleRow: View {
    let status: ModuleStatus

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: ModuleIcon.of(status.id)).frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(status.title)
                if let hint = status.hint, status.state != .ready {
                    Text(hint).font(.caption).foregroundStyle(Theme.dim).lineLimit(2)
                }
            }
        }
        .foregroundStyle(status.state == .unavailable ? AnyShapeStyle(Theme.dim) : AnyShapeStyle(.primary))
    }
}

// MARK: - iPad

/// main-plus's three columns. The Work panel is an inspector column in landscape; in portrait (and
/// whenever three columns don't fit, core `shellWorkPlacement`) it opens in a sheet from the
/// toolbar instead, so it never covers the centre column. Files or Changes open beside the pane
/// from the toolbar.
struct WideShell: View {
    let host: Host
    let modules: ModulesController
    let hub: HubController
    /// The Work column is shown (landscape; it starts open).
    @State private var showWork = true
    /// The Work sheet is up (portrait; it starts closed).
    @State private var workSheet = false
    @State private var size: CGSize = .zero
    @State private var side: String?
    @State private var showModules = false
    @State private var setup: ModuleStatus?

    /// Where the Work panel goes at this size (a column until the size is known).
    private var workPlacement: WorkPlacement {
        size.width > 0 ? shellWorkPlacement(width: UInt32(size.width), height: UInt32(size.height)) : .column
    }

    var body: some View {
        let plan = modules.shell
        let asSheet = workPlacement == .sheet
        HStack(spacing: 0) {
            if !plan.left.isEmpty {
                VStack(spacing: 0) {
                    ForEach(plan.left) { s in
                        cell(s, .column)
                            .frame(maxHeight: s.id == "agents" ? .infinity : 200)
                        Divider()
                    }
                }
                .frame(width: 320)
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("shell.column.left")
                Divider()
            }
            VStack(spacing: 0) {
                if plan.center.isEmpty {
                    ContentUnavailableView("No pane", systemImage: "rectangle.split.2x1", description: Text("Turn on Tabs or Panes in Modules."))
                }
                ForEach(plan.center) { s in
                    // The strip takes the height it needs (its header, chips and pane switcher:
                    // a fixed 120 pt pushed the header with New out of reach); the pane the rest.
                    if s.id == "tabs" {
                        cell(s, .column).fixedSize(horizontal: false, vertical: true)
                    } else {
                        cell(s, .column).frame(maxHeight: .infinity)
                    }
                    Divider()
                }
            }
            .frame(maxWidth: .infinity)
            .accessibilityElement(children: .contain)
                .accessibilityIdentifier("shell.column.center")
            if let id = side, let s = plan.side.first(where: { $0.id == id }) {
                Divider()
                ScrollView { cell(s, .column) }
                    .frame(width: 340)
                    .accessibilityElement(children: .contain)
                .accessibilityIdentifier("shell.column.side")
            }
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
        .inspector(isPresented: Binding(get: { !asSheet && showWork && !plan.right.isEmpty }, set: { if !asSheet { showWork = $0 } })) {
            TabModules(host: host, modules: modules, hub: hub, entries: plan.right, placement: .column)
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("shell.column.right")
                .inspectorColumnWidth(min: 260, ideal: 320, max: 420)
        }
        .sheet(isPresented: Binding(get: { asSheet && workSheet && !plan.right.isEmpty }, set: { workSheet = $0 })) {
            NavigationStack {
                TabModules(host: host, modules: modules, hub: hub, entries: plan.right, placement: .column)
                    .navigationTitle("Work")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { workSheet = false } } }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("shell.work.sheet")
        }
        // Turning to landscape puts an open sheet's panel back in its column.
        .onChange(of: asSheet) { _, sheet in if !sheet && workSheet { workSheet = false; showWork = true } }
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                ForEach(plan.side) { s in
                    Button { side = side == s.id ? nil : s.id } label: { Label(s.title, systemImage: ModuleIcon.of(s.id)) }
                        .accessibilityIdentifier("shell.side.\(s.id)")
                }
                if !plan.right.isEmpty {
                    Button { if asSheet { workSheet.toggle() } else { showWork.toggle() } } label: { Label("Work", systemImage: "briefcase") }
                        .accessibilityIdentifier("shell.work")
                        .accessibilityValue(asSheet ? "sheet" : "column")
                }
                Menu {
                    ForEach(plan.menu) { s in
                        Button(s.title, systemImage: ModuleIcon.of(s.id)) { setup = s }
                    }
                    Button("Modules…", systemImage: "puzzlepiece.extension") { showModules = true }
                } label: { Label("More", systemImage: "ellipsis.circle") }
                .accessibilityIdentifier("shell.menu")
            }
        }
        .sheet(isPresented: $showModules) {
            NavigationStack {
                ModulesScreen(host: host, modules: modules, hub: hub)
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { showModules = false } } }
            }
        }
        .sheet(item: $setup) { s in
            NavigationStack {
                ScrollView { cell(s, .column) }
                    .navigationTitle(s.title)
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { setup = nil } } }
            }
        }
    }

    private func cell(_ s: ModuleStatus, _ p: ModuleContext.Placement) -> some View {
        ModuleView(ctx: ModuleContext(host: host, status: s, modules: modules, hub: hub, placement: p))
    }
}
