import SwiftUI

/// Layouts for one host: a picker over the built-in and user layouts (hc doc `donut.layouts`) and
/// a generic grouped renderer that draws any of them. Re-renders on hub events.
struct LayoutsScreen: View {
    let hub: HubController
    let host: Host
    @State private var catalog: LayoutCatalog?
    @State private var selected = "agents"
    @State private var view: LayoutView?
    @State private var error: String?
    @State private var rerender: Task<Void, Never>?

    private var selectedInfo: LayoutInfo? { catalog?.layouts.first { $0.id == selected } }

    var body: some View {
        content
        .navigationTitle(selectedInfo?.name ?? "Layouts")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) { picker }
        }
        .refreshable { await loadCatalog(); await render() }
        .task { await loadCatalog() }
        .task(id: selected) { view = nil; await render() }
        .onChange(of: hub.agents) { _, _ in scheduleRender() }
        .onDisappear { rerender?.cancel() }
    }

    /// Board styles (Kanban) draw their groups as columns; the problems go above them.
    private func board(_ view: LayoutView) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if let p = catalog?.problem {
                Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.orange).padding(.horizontal)
            }
            if let p = view.problem {
                Label(p, systemImage: "info.circle").font(.footnote).foregroundStyle(Theme.dim).padding(.horizontal)
            }
            BoardView(hub: hub, host: host, view: view)
        }
    }

    /// A `board` layout (Kanban) is drawn as columns, a `grid` layout as the Wall, a `focus`
    /// layout one agent at a time; every other style as the grouped list.
    @ViewBuilder private var content: some View {
        if error == nil, let view, view.style == .focus {
            FocusLayoutView(hub: hub, host: host, view: view)
        } else if error == nil, let view, view.style == .board {
            board(view)
        } else if error == nil, let view, view.style == .grid {
            WallView(hub: hub, host: host, view: view, catalogProblem: catalog?.problem)
        } else {
            list
        }
    }

    private var list: some View {
        List {
            if let p = catalog?.problem {
                Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.orange)
            }
            if let p = view?.problem {
                Label(p, systemImage: "info.circle").font(.footnote).foregroundStyle(Theme.dim)
            }
            if let error {
                Section { Text(error).foregroundStyle(Theme.dim) }
            } else if let view {
                if view.groups.isEmpty {
                    Text("Nothing matches this layout").foregroundStyle(Theme.dim)
                }
                ForEach(view.groups, id: \.key) { g in
                    Section {
                        if g.items.isEmpty { Text("Empty").font(.footnote).foregroundStyle(Theme.dim) }
                        ForEach(g.items, id: \.address) { item in
                            NavigationLink { TerminalScreen(host: host, command: hub.attachCommand(item.address)) } label: {
                                LayoutCardView(hub: hub, item: item, card: view.card, tailLines: view.tailLines)
                            }
                            .contextMenu { pinButton(item) }
                        }
                    } header: {
                        HStack { Text(g.title); Spacer(); Text("\(g.items.count)").monospacedDigit() }
                    }
                }
                if view.truncated {
                    Text("Showing \(view.groups.reduce(0) { $0 + $1.items.count }) of \(view.total)").font(.footnote).foregroundStyle(Theme.dim)
                }
            } else {
                HStack { ProgressView(); Text("Rendering…").foregroundStyle(Theme.dim) }
            }
        }
    }

    private func pinButton(_ i: LayoutItem) -> some View {
        let on = FocusPins.shared.isPinned(host: host.id, address: i.address)
        return Button(on ? "Unpin" : "Pin", systemImage: on ? "pin.slash" : "pin") { FocusPins.shared.toggle(host: host.id, address: i.address, name: i.name) }
    }

    private var picker: some View {
        Menu {
            if let catalog {
                let builtins = catalog.layouts.filter(\.builtin)
                let mine = catalog.layouts.filter { !$0.builtin }
                Picker("Layout", selection: $selected) {
                    ForEach(builtins, id: \.id) { l in Label(l.name, systemImage: Self.icon(l.style)).tag(l.id) }
                }
                if !mine.isEmpty {
                    Section("On this host") {
                        Picker("Your layouts", selection: $selected) {
                            ForEach(mine, id: \.id) { l in Label(l.name, systemImage: Self.icon(l.style)).tag(l.id) }
                        }
                    }
                }
            }
        } label: {
            Label("Layout", systemImage: "square.grid.2x2")
        }
        .accessibilityIdentifier("layout-picker")
    }

    static func icon(_ s: LayoutStyle) -> String {
        switch s {
        case .list: "list.bullet"
        case .board: "rectangle.split.3x1"
        case .grid: "square.grid.2x2"
        case .focus: "scope"
        }
    }

    private func loadCatalog() async {
        guard let h = hub.hub else { return }
        let c = await h.layouts()
        catalog = c
        if !c.layouts.contains(where: { $0.id == selected }) { selected = c.layouts.first?.id ?? "agents" }
    }

    private func render() async {
        guard let h = hub.hub else { error = "Not connected to hc"; return }
        do { view = try await h.render(layoutId: selected); error = nil }
        catch { self.error = TerminalController.describe(error) }
    }

    /// Hub events come in bursts: one render per second at most.
    private func scheduleRender() {
        guard rerender == nil else { return }
        rerender = Task {
            try? await Task.sleep(for: .seconds(1))
            if !Task.isCancelled { await render() }
            rerender = nil
        }
    }
}
