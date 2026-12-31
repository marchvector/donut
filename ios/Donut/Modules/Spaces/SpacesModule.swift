import SwiftUI

/// Spaces (#72): herdr-app's spaces from the host's `herdr-app` doc and its other machines', as
/// nest-side draws them: a colour (or letter) mark, the name, the repo and branch, nested spaces
/// under their parent (~/.herdr-nest.json), and per `space_tabs` the space's tabs, with a split
/// tab's panes under it per the Tabs module's `split_panes`. Tapping selects (phone-local);
/// the layout is never changed from here.
struct SpacesModule: View {
    let ctx: ModuleContext

    var body: some View {
        let c = HerdrController.of(ctx.host)
        let v = c.view(ctx)
        let letters = ctx.setting("space_marks") == "letter"
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 2) {
                HerdrNotice(view: v, controller: c, ctx: ctx).padding(.horizontal)
                ForEach(v?.spaces ?? [], id: \.id) { s in
                    SpaceRow(space: s, letters: letters, clickTabs: ctx.setting("space_tabs") == "click", controller: c)
                }
                if let n = v?.skipped, n > 0 {
                    Text("\(n) unreadable entries skipped").font(.caption).foregroundStyle(Theme.dim).padding(.horizontal)
                }
            }
            .padding(.vertical, 8)
        }
        .refreshable { c.refresh() }
        .task { await ctx.hub.startIfNeeded() }
        .accessibilityIdentifier("spaces.list")
    }
}

private struct SpaceRow: View {
    let space: HerdrSpace
    let letters: Bool
    let clickTabs: Bool
    let controller: HerdrController

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                mark
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 6) {
                        Text(space.name).font(.body.weight(space.active ? .semibold : .regular)).lineLimit(1)
                        if let m = space.machine {
                            Text(m).font(.caption2).padding(.horizontal, 4).background(Theme.dim.opacity(0.15), in: Capsule())
                        }
                    }
                    if let tail = space.gitTail ?? gitLine {
                        Text(tail).font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
                            .accessibilityIdentifier("spaces.git.\(space.name)")
                    }
                }
                Spacer(minLength: 4)
                if let g = space.git, g.ahead + g.behind > 0 {
                    Text(aheadBehind(g)).font(Theme.monoSmall).foregroundStyle(Theme.dim)
                }
                HerdrStatusDot(status: space.status)
                if space.kids > 0 {
                    Button { controller.local { $0.toggleSpaceFold(space: space.id) } } label: {
                        Image(systemName: space.folded ? "chevron.right.2" : "chevron.down.2").font(.caption)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(space.folded ? "Show nested spaces" : "Hide nested spaces")
                    .accessibilityIdentifier("spaces.fold.\(space.name)")
                }
                if clickTabs, space.tabs.count > 1 {
                    Button { controller.local { $0.toggleTabs(space: space.id) } } label: {
                        Image(systemName: space.tabsListed ? "chevron.up" : "chevron.down").font(.caption)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(space.tabsListed ? "Hide tabs" : "Show tabs")
                    .accessibilityIdentifier("spaces.tabs.\(space.name)")
                }
            }
            .padding(.vertical, 8)
            .padding(.leading, 16 + CGFloat(space.depth) * 18)
            .padding(.trailing, 16)
            .background(space.active ? Theme.accent.opacity(0.12) : .clear)
            .contentShape(Rectangle())
            .onTapGesture { controller.local { $0.selectSpace(space: space.id) } }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(space.active ? [.isButton, .isSelected] : .isButton)
            .accessibilityIdentifier("spaces.row.\(space.name)")
            if space.tabsListed {
                ForEach(space.tabs, id: \.id) { t in
                    TabLine(space: space, tab: t, controller: controller)
                }
            }
        }
    }

    @ViewBuilder private var mark: some View {
        if letters {
            Text(space.letter).font(.caption.weight(.bold)).frame(width: 22, height: 22)
                .background(Herdr.color(space.color).opacity(0.3), in: RoundedRectangle(cornerRadius: 5))
        } else {
            RoundedRectangle(cornerRadius: 2).fill(Herdr.color(space.color)).frame(width: 5, height: 26)
        }
    }

    private var gitLine: String? { space.git.map { g in [g.repo, g.branch].compactMap { $0 }.joined(separator: " · ") } }

    private func aheadBehind(_ g: HerdrGit) -> String {
        [g.ahead > 0 ? "↑\(g.ahead)" : nil, g.behind > 0 ? "↓\(g.behind)" : nil].compactMap { $0 }.joined(separator: " ")
    }
}

/// A tab under its space, with a split tab's panes under it.
private struct TabLine: View {
    let space: HerdrSpace
    let tab: HerdrTab
    let controller: HerdrController

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text("\(tab.index)").font(Theme.monoSmall).foregroundStyle(Theme.dim)
                Text(tab.label).font(.subheadline).italic(tab.pending).lineLimit(1)
                Spacer()
                HerdrStatusDot(status: tab.status)
            }
            .padding(.vertical, 5)
            .padding(.leading, 48 + CGFloat(space.depth) * 18).padding(.trailing, 16)
            .background(tab.active && space.active ? Theme.accent.opacity(0.08) : .clear)
            .contentShape(Rectangle())
            .onTapGesture { controller.local { $0.selectTab(space: space.id, tab: tab.id) } }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            .accessibilityIdentifier("spaces.tab.\(tab.label)")
            if tab.panesListed {
                ForEach(tab.panes, id: \.id) { p in
                    HStack(spacing: 8) {
                        Image(systemName: p.isAgent ? "sparkle" : "terminal").font(.caption2).foregroundStyle(Theme.dim)
                        Text(p.label).font(.caption).lineLimit(1)
                        Spacer()
                        HerdrStatusDot(status: p.status)
                    }
                    .padding(.vertical, 3)
                    .padding(.leading, 68 + CGFloat(space.depth) * 18).padding(.trailing, 16)
                    .contentShape(Rectangle())
                    .onTapGesture {
                        controller.local { $0.selectTab(space: space.id, tab: tab.id); $0.selectPane(tab: tab.id, pane: p.id) }
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isButton)
                    .accessibilityIdentifier("spaces.pane.\(p.label)")
                }
            }
        }
    }
}
