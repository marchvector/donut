import SwiftUI

/// One item of a layout, drawn as the layout's card asks. Tail and chat cards read the screen
/// or transcript lazily and again whenever the item's status changes.
struct LayoutCardView: View {
    let hub: HubController
    let item: LayoutItem
    let card: LayoutCard
    let tailLines: UInt32
    @State private var detail: String?

    /// Changes whenever hc reports the item changed, so lazy reads refresh.
    private var revision: String { "\(item.address)|\(item.state)|\(item.turn)|\(item.statusMs ?? 0)" }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 10) {
                Circle().fill(Self.color(item.state)).frame(width: 9, height: 9)
                Text(item.name).lineLimit(1)
                if let m = item.machine { Text(m).font(.caption2).foregroundStyle(Theme.dim) }
                if let b = item.branch {
                    Label(b, systemImage: "arrow.triangle.branch").font(.caption2.monospaced())
                        .foregroundStyle(Theme.dim).lineLimit(1).truncationMode(.middle)
                        .accessibilityLabel("branch \(b)")
                }
            }
            switch card {
            case .status:
                Text(Self.subtitle(item)).font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
            case .metrics:
                Text(metrics).font(.caption.monospacedDigit()).foregroundStyle(Theme.dim).lineLimit(1)
            case .tail:
                Text(detail ?? "…").font(Theme.monoSmall).foregroundStyle(Theme.dim)
                    .lineLimit(Int(tailLines)).frame(maxWidth: .infinity, alignment: .leading)
                    .task(id: revision) { detail = await tail() }
            case .chat:
                if item.hasTranscript {
                    Text(detail ?? "…").font(.caption).lineLimit(4)
                        .task(id: revision) { detail = await lastBubble() }
                } else {
                    Text(Self.subtitle(item)).font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var metrics: String {
        var parts = [item.state, "turn \(item.turn)"]
        if let ms = item.statusMs {
            let ago = Date().timeIntervalSince(Date(timeIntervalSince1970: Double(ms) / 1000))
            parts.append(Self.age(ago))
        }
        return parts.joined(separator: " · ")
    }

    private func tail() async -> String {
        guard let h = hub.hub else { return "" }
        guard let text = try? await h.readScreen(address: item.address, lines: tailLines) else { return "Couldn't read the screen." }
        var lines = text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        while let l = lines.last, l.trimmingCharacters(in: .whitespaces).isEmpty { lines.removeLast() }
        return lines.suffix(Int(tailLines)).joined(separator: "\n")
    }

    private func lastBubble() async -> String {
        guard let h = hub.hub, let bubbles = try? await h.transcript(address: item.address, limit: 4) else { return "Couldn't read the conversation." }
        return bubbles.last(where: { $0.kind != .tool })?.text ?? "No messages yet"
    }

    static func subtitle(_ i: LayoutItem) -> String {
        var s = i.blocked ? "blocked · \(i.blockedKind ?? "needs input")" : i.state
        if let m = i.message, !m.isEmpty { s += " · \(m)" }
        return s
    }

    static func color(_ state: String) -> Color {
        switch state {
        case "blocked": .orange
        case "working": .green
        case "error", "lost": .red
        default: .gray
        }
    }

    static func age(_ seconds: TimeInterval) -> String {
        switch max(0, seconds) {
        case ..<60: "now"
        case ..<3600: "\(Int(seconds / 60))m ago"
        case ..<86400: "\(Int(seconds / 3600))h ago"
        default: "\(Int(seconds / 86400))d ago"
        }
    }
}
