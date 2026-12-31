import SwiftUI

/// Tabs (#73): the selected space's tabs as herdr-app's tab strip (number, label, status; the
/// rest behind an overflow menu), the space picker, and New tab / New agent into this space
/// (`terminal.run` with herdr.space / herdr.tab labels; herdr-app adopts it). A split tab's panes
/// get a switcher under the strip when `split_panes` is on. Selecting is phone-local; tabs are
/// never renamed, moved, closed or split from here.
struct TabsModule: View {
    let ctx: ModuleContext
    @State private var askPrompt = false
    @State private var prompt = ""

    /// Tabs shown in the strip before the rest go behind the overflow menu.
    private let stripMax = 6

    var body: some View {
        let c = HerdrController.of(ctx.host)
        let v = c.view(ctx)
        let space = v?.spaces.first { $0.id == v?.activeSpace }
        VStack(alignment: .leading, spacing: 8) {
            HerdrNotice(view: v, controller: c, ctx: ctx)
            if let v, let space {
                HStack(spacing: 8) {
                    Menu {
                        ForEach(v.spaces, id: \.id) { s in
                            Button { c.local { $0.selectSpace(space: s.id) } } label: {
                                Label(s.machine.map { "\(s.name) (\($0))" } ?? s.name, systemImage: s.active ? "checkmark" : "square")
                            }
                        }
                    } label: {
                        HStack(spacing: 6) {
                            RoundedRectangle(cornerRadius: 2).fill(Herdr.color(space.color)).frame(width: 4, height: 18)
                            Text(space.name).font(.headline).lineLimit(1)
                            Image(systemName: "chevron.up.chevron.down").font(.caption2)
                        }
                    }
                    .accessibilityIdentifier("tabs.space")
                    Spacer()
                    newMenu(c, space)
                }
                strip(c, v, space)
                if let tab = v.strip.first(where: { $0.active }), tab.panesListed {
                    Picker("Pane", selection: Binding(get: { v.activePane ?? "" },
                                                      set: { p in c.local { $0.selectPane(tab: tab.id, pane: p) } })) {
                        ForEach(tab.panes, id: \.id) { p in Text(p.label).tag(p.id) }
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("tabs.panes")
                }
                if let tab = v.strip.first(where: { $0.active }), tab.pending {
                    Label("Starting… herdr-app hasn't added it to the layout yet.", systemImage: "hourglass")
                        .font(.footnote).foregroundStyle(Theme.dim).accessibilityIdentifier("tabs.pending")
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .task { await ctx.hub.startIfNeeded() }
        .alert("New agent", isPresented: $askPrompt) {
            TextField("What should it do?", text: $prompt).accessibilityIdentifier("tabs.new.prompt")
            Button("Start") {
                let p = prompt
                prompt = ""
                if let s = c.view(ctx)?.activeSpace { Task { await c.newTab(space: s, agent: true, prompt: p) } }
            }
            .accessibilityIdentifier("tabs.new.start")
            Button("Cancel", role: .cancel) { prompt = "" }
        } message: {
            Text("Starts Claude in a new tab of this space.")
        }
    }

    private func newMenu(_ c: HerdrController, _ space: HerdrSpace) -> some View {
        Menu {
            Button { Task { await c.newTab(space: space.id, agent: false, prompt: "") } } label: { Label("New tab", systemImage: "terminal") }
                .accessibilityIdentifier("tabs.new.shell")
            Button { askPrompt = true } label: { Label("New agent…", systemImage: "sparkle") }
                .accessibilityIdentifier("tabs.new.agent")
        } label: {
            if c.starting { ProgressView() } else { Image(systemName: "plus.circle") }
        }
        .disabled(c.starting)
        .accessibilityLabel("New")
        .accessibilityIdentifier("tabs.new")
    }

    private func strip(_ c: HerdrController, _ v: HerdrView, _ space: HerdrSpace) -> some View {
        let shown = Array(v.strip.prefix(stripMax))
        let rest = v.strip.dropFirst(stripMax)
        return HStack(spacing: 6) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    ForEach(shown, id: \.id) { t in chip(c, space, t) }
                }
            }
            if !rest.isEmpty {
                Menu {
                    ForEach(Array(rest), id: \.id) { t in
                        Button { c.local { $0.selectTab(space: space.id, tab: t.id) } } label: {
                            Text("\(t.index) \(t.label)\(t.status == .blocked ? " · needs you" : "")")
                        }
                    }
                } label: {
                    Text("+\(rest.count)").font(.caption.weight(.semibold))
                        .padding(.horizontal, 8).padding(.vertical, 5)
                        .background(rest.contains { $0.active } ? Theme.accent.opacity(0.25) : Theme.dim.opacity(0.12), in: Capsule())
                }
                .accessibilityLabel("\(rest.count) more tabs")
                .accessibilityIdentifier("tabs.overflow")
            }
        }
    }

    private func chip(_ c: HerdrController, _ space: HerdrSpace, _ t: HerdrTab) -> some View {
        Button { c.local { $0.selectTab(space: space.id, tab: t.id) } } label: {
            HStack(spacing: 4) {
                Text("\(t.index)").font(Theme.monoSmall).foregroundStyle(Theme.dim)
                Text(t.label).font(.subheadline).italic(t.pending).lineLimit(1)
                if t.status == .blocked || t.status == .done { HerdrStatusDot(status: t.status) }
            }
            .padding(.horizontal, 10).padding(.vertical, 5)
            .background(t.active ? Theme.accent.opacity(0.25) : Theme.dim.opacity(0.12), in: Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityValue(Herdr.word(t.status))
        .accessibilityAddTraits(t.active ? .isSelected : [])
        .accessibilityIdentifier("tabs.tab.\(t.label)")
    }
}
