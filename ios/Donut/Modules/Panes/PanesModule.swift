import SwiftUI

/// Panes (#73): the selected tab's panes. `layout` single: one at a time, with a switcher (and a
/// swipe between them); split: every pane of the tab, stacked. Each has a header (name, status,
/// folder, zoom) over a peek of its screen; zoom opens the pane's terminal full screen. Focus and
/// zoom are phone-local: herdr-app's own focus and layout are never changed from here.
struct PanesModule: View {
    let ctx: ModuleContext

    var body: some View {
        let c = HerdrController.of(ctx.host)
        let v = c.view(ctx)
        let panes = v?.panes ?? []
        let active = panes.first { $0.active } ?? panes.first
        let tab = v?.strip.first { $0.active }
        VStack(alignment: .leading, spacing: 8) {
            HerdrNotice(view: v, controller: c, ctx: ctx)
            if let tab, let active {
                if ctx.setting("layout") == "single" {
                    if panes.count > 1 {
                        Picker("Pane", selection: Binding(get: { active.id }, set: { p in c.local { $0.selectPane(tab: tab.id, pane: p) } })) {
                            ForEach(panes, id: \.id) { p in Text(p.label).tag(p.id) }
                        }
                        .pickerStyle(.segmented)
                        .accessibilityIdentifier("panes.switcher")
                    }
                    TabView(selection: Binding(get: { active.id }, set: { p in c.local { $0.selectPane(tab: tab.id, pane: p) } })) {
                        ForEach(panes, id: \.id) { p in
                            PaneCard(ctx: ctx, pane: p, controller: c, tab: tab.id).tag(p.id)
                        }
                    }
                    .tabViewStyle(.page(indexDisplayMode: panes.count > 1 ? .automatic : .never))
                    .frame(minHeight: 340)
                } else {
                    ForEach(panes, id: \.id) { p in
                        PaneCard(ctx: ctx, pane: p, controller: c, tab: tab.id)
                    }
                }
            } else if v?.loaded == true, !(v?.spaces.isEmpty ?? true) {
                Text("This tab has no panes yet.").font(.subheadline).foregroundStyle(Theme.dim)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .task { await ctx.hub.startIfNeeded() }
        .navigationDestination(isPresented: Binding(get: { v?.zoomed == true && active?.terminal != nil },
                                                    set: { on in if !on { c.local { $0.setZoomed(zoomed: false) } } })) {
            if let t = active?.terminal { TerminalScreen(host: ctx.host, command: ctx.hub.attachCommand(t)) }
        }
    }
}

/// One pane: its header and a peek at its screen.
private struct PaneCard: View {
    let ctx: ModuleContext
    let pane: HerdrPane
    let controller: HerdrController
    let tab: String
    @State private var screen = ""

    /// Lines kept, everything else that is a control or format character (bidi overrides) dropped.
    static func clean(_ s: String) -> String {
        var out = String.UnicodeScalarView()
        for u in s.unicodeScalars where u == "\n" || !(u.properties.generalCategory == .control || u.properties.generalCategory == .format) {
            out.append(u)
        }
        return String(out)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: pane.isAgent ? "sparkle" : "terminal").foregroundStyle(pane.isAgent ? AnyShapeStyle(Theme.accent) : AnyShapeStyle(Theme.dim))
                VStack(alignment: .leading, spacing: 1) {
                    Text(pane.label).font(.headline).lineLimit(1)
                    if let f = pane.folder { Text(f).font(.caption).foregroundStyle(Theme.dim).lineLimit(1) }
                }
                Spacer()
                HerdrStatusDot(status: pane.status)
                if pane.terminal != nil {
                    Button {
                        controller.local { $0.selectPane(tab: tab, pane: pane.id); $0.setZoomed(zoomed: true) }
                    } label: { Image(systemName: "arrow.up.left.and.arrow.down.right") }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Zoom")
                    .accessibilityIdentifier("panes.zoom.\(pane.label)")
                }
            }
            .contentShape(Rectangle())
            // Picking a pane focuses it: Files, Changes and Account follow (phone-local).
            .onTapGesture { controller.local { $0.selectPane(tab: tab, pane: pane.id) } }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("panes.header.\(pane.label)")
            if let m = pane.module {
                Text("A herdr-app \(m) pane: not shown on the phone.").font(.footnote).foregroundStyle(Theme.dim)
            } else if pane.terminal != nil {
                Text(screen.isEmpty ? " " : screen)
                    .font(Theme.monoSmall).lineLimit(14)
                    .frame(maxWidth: .infinity, alignment: .topLeading)
                    .padding(8)
                    .background(Theme.dim.opacity(0.08), in: RoundedRectangle(cornerRadius: 6))
                    .accessibilityIdentifier("panes.peek.\(pane.label)")
            } else {
                Text("No terminal in this pane.").font(.footnote).foregroundStyle(Theme.dim)
            }
        }
        .padding(10)
        .background(pane.active ? Theme.accent.opacity(0.06) : .clear, in: RoundedRectangle(cornerRadius: 8))
        .task(id: pane.terminal) {
            guard let t = pane.terminal else { return }
            // The host's screen text is untrusted: capped, without control or bidi characters.
            let s = Self.clean(String((await ctx.hub.peek(t)).suffix(16_384)))
            screen = s.split(separator: "\n", omittingEmptySubsequences: false).suffix(14).joined(separator: "\n")
        }
    }
}
