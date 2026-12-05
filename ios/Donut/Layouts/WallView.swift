import SwiftUI

/// The Wall (#4): every item of a `grid` layout as a small live screen, like a security-camera
/// wall. 2/3/4 columns by width (`wallColumns`, shared with Android). Cards refresh when their
/// item's status or turn changes; the core reads each terminal at most once per 2 s however
/// often they ask (`HcHub.wallTail`). Read-only: a tap zooms to the full terminal, and nothing on
/// the wall sends input.
struct WallView: View {
    let hub: HubController
    let host: Host
    let view: LayoutView
    /// The layout catalog's problem (a refused `donut.layouts` doc), shown above the wall.
    var catalogProblem: String? = nil

    private var count: Int { view.groups.reduce(0) { $0 + $1.items.count } }

    var body: some View {
        GeometryReader { geo in
            let columns = Array(repeating: GridItem(.flexible(), spacing: 8, alignment: .top),
                                count: Int(wallColumns(width: Double(geo.size.width))))
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    if let p = catalogProblem {
                        Label(p, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(.orange)
                    }
                    if let p = view.problem {
                        Label(p, systemImage: "info.circle").font(.footnote).foregroundStyle(Theme.dim)
                    }
                    if count == 0 {
                        Text("Nothing matches this layout").foregroundStyle(Theme.dim)
                    }
                    LazyVGrid(columns: columns, alignment: .leading, spacing: 8) {
                        ForEach(view.groups.filter { !$0.items.isEmpty }, id: \.key) { g in
                            Section {
                                ForEach(g.items, id: \.address) { item in
                                    NavigationLink {
                                        TerminalScreen(host: host, command: hub.attachCommand(item.address))
                                    } label: {
                                        WallCard(hub: hub, item: item, lines: view.tailLines)
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityIdentifier("wall-card-\(item.address)")
                                }
                            } header: {
                                if view.groups.count > 1 {
                                    Text("\(g.title) · \(g.items.count)").font(.footnote.weight(.semibold))
                                        .foregroundStyle(Theme.dim).frame(maxWidth: .infinity, alignment: .leading)
                                }
                            }
                        }
                    }
                    if view.truncated {
                        Text("Showing \(count) of \(view.total)").font(.footnote).foregroundStyle(Theme.dim)
                    }
                }
                .padding(8)
            }
        }
        .accessibilityIdentifier("wall")
    }
}

/// One mini-screen: name, status and the last lines of the screen, re-read on status/turn
/// changes and when the core asks for a retry (a change it held back, a working agent's refresh).
struct WallCard: View {
    let hub: HubController
    let item: LayoutItem
    let lines: UInt32
    @State private var tail: WallTail?
    @State private var failed: String?

    /// Changes whenever hc reports the item changed.
    private var revision: String { "\(item.address)|\(item.state)|\(item.turn)|\(item.statusMs ?? 0)|\(lines)" }

    private var screen: String {
        guard let tail else { return failed ?? "…" }
        return tail.lines.isEmpty ? "(blank screen)" : tail.lines.joined(separator: "\n")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Circle().fill(LayoutCardView.color(item.state)).frame(width: 8, height: 8)
                Text(item.name).font(.caption.weight(.semibold)).lineLimit(1)
                Spacer(minLength: 0)
                if let m = item.machine { Text(m).font(.caption2).foregroundStyle(Theme.dim).lineLimit(1) }
            }
            Text(screen)
                .font(.system(size: 9, design: .monospaced))
                .foregroundStyle(tail == nil ? Theme.dim : .primary)
                .lineLimit(Int(lines), reservesSpace: true)
                .frame(maxWidth: .infinity, alignment: .topLeading)
            if item.blocked || (tail?.problem ?? failed) != nil {
                Text(item.blocked ? LayoutCardView.subtitle(item) : (tail?.problem ?? failed ?? ""))
                    .font(.caption2).foregroundStyle(item.blocked ? .orange : Theme.dim).lineLimit(1)
            }
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color(.secondarySystemBackground)))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(item.blocked ? Color.orange : Color.clear, lineWidth: 2))
        .contentShape(RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .combine)
        .task(id: revision) { await refresh() }
    }

    /// Ask the core until the card is current; the core decides when hc is actually read.
    private func refresh() async {
        guard let h = hub.hub else { failed = "Not connected to hc"; return }
        while !Task.isCancelled {
            let wait: UInt64
            do {
                let t = try await h.wallTail(address: item.address, lines: lines)
                tail = t
                failed = nil
                guard let ms = t.retryAfterMs else { return }
                wait = ms
            } catch {
                failed = TerminalController.describe(error)
                wait = 2000
            }
            try? await Task.sleep(for: .milliseconds(Int(min(wait, 60_000))))
        }
    }
}
