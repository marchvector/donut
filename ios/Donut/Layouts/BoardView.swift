import SwiftUI

/// The `board` style (Kanban, #3): a layout's groups as columns, scrolled sideways on a phone and
/// snapping to a column. The group hc marks for attention (Blocked) is drawn apart. Tap a card to
/// attach; long-press to peek at its screen (with Open and a full Peek sheet in the menu).
struct BoardView: View {
    let hub: HubController
    let host: Host
    let view: LayoutView
    @State private var peeking: LayoutItem?
    @State private var peekText = ""

    var body: some View {
        ScrollView(.horizontal) {
            LazyHStack(alignment: .top, spacing: 12) {
                ForEach(view.groups, id: \.key) { g in column(g) }
            }
            .scrollTargetLayout()
            .padding(.horizontal)
            .padding(.vertical, 8)
        }
        .scrollTargetBehavior(.viewAligned)
        .scrollIndicators(.hidden)
        .safeAreaInset(edge: .bottom) {
            if view.truncated {
                Text("Showing \(view.groups.reduce(0) { $0 + $1.items.count }) of \(view.total)")
                    .font(.footnote).foregroundStyle(Theme.dim).padding(6)
            }
        }
        .sheet(item: $peeking) { item in
            NavigationStack {
                ScrollView { Text(peekText).font(Theme.monoSmall).frame(maxWidth: .infinity, alignment: .leading).padding() }
                    .navigationTitle(item.name).navigationBarTitleDisplayMode(.inline)
                    .task { peekText = "…"; peekText = await hub.peek(item.address) }
            }
            .presentationDetents([.medium, .large])
        }
        .accessibilityIdentifier("layout-board")
    }

    private func column(_ g: LayoutGroup) -> some View {
        let tint: Color = g.attention ? .orange : Theme.dim
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                if g.attention { Image(systemName: "exclamationmark.circle.fill") }
                Text(g.title).font(.headline)
                Spacer()
                Text("\(g.items.count)").font(.subheadline.monospacedDigit())
            }
            .foregroundStyle(g.attention ? .orange : .primary)
            ScrollView(.vertical) {
                LazyVStack(spacing: 8) {
                    if g.items.isEmpty {
                        Text(g.attention ? "Nothing needs you" : "Empty").font(.footnote).foregroundStyle(Theme.dim)
                            .frame(maxWidth: .infinity).padding(.vertical, 24)
                    }
                    ForEach(g.items, id: \.address) { item in card(item, attention: g.attention) }
                }
            }
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 14).fill(tint.opacity(g.attention ? 0.12 : 0.08)))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(tint.opacity(g.attention ? 0.8 : 0.2), lineWidth: g.attention ? 2 : 1))
        .containerRelativeFrame(.horizontal) { w, _ in min(w * 0.82, 340) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("board-column-\(g.key)")
    }

    private func card(_ item: LayoutItem, attention: Bool) -> some View {
        NavigationLink { TerminalScreen(host: host, command: hub.attachCommand(item.address)) } label: {
            VStack(alignment: .leading, spacing: 4) {
                LayoutCardView(hub: hub, item: item, card: view.card, tailLines: view.tailLines)
                if item.blocked {
                    Text(item.blockedKind ?? "needs input").font(.caption2.bold()).foregroundStyle(.orange)
                }
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 10).fill(Color(.secondarySystemBackground)))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(attention ? Color.orange.opacity(0.6) : .clear))
            .contentShape(RoundedRectangle(cornerRadius: 10))
        }
        .buttonStyle(.plain)
        .contextMenu {
            NavigationLink { TerminalScreen(host: host, command: hub.attachCommand(item.address)) } label: {
                Label("Open", systemImage: "terminal")
            }
            Button("Peek", systemImage: "eye") { peeking = item }
        } preview: {
            BoardPeekPreview(hub: hub, item: item)
        }
    }
}

/// The long-press preview: the bottom of the item's screen, read when the preview opens.
private struct BoardPeekPreview: View {
    let hub: HubController
    let item: LayoutItem
    @State private var text = "…"

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(item.name).font(.headline).lineLimit(1)
            Text(text).font(Theme.monoSmall).frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding()
        .frame(width: 360, alignment: .topLeading)
        .task {
            guard let h = hub.hub else { text = ""; return }
            text = (try? await h.screenTail(address: item.address, lines: 20)) ?? "Couldn't read the screen."
        }
    }
}

extension LayoutItem: Identifiable { public var id: String { address } }
