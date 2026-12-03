import SwiftUI

/// An agent's Claude conversation as bubbles, refreshed while open. Read-only: replying happens
/// in the terminal (compose there), so nothing here can type into an agent by accident.
struct ChatView: View {
    let hub: HubController
    let agent: AgentRow
    let host: Host
    @State private var bubbles: [Bubble] = []
    @State private var error: String?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 8) {
                    if let error { Text(error).font(.footnote).foregroundStyle(Theme.dim).padding() }
                    ForEach(Array(bubbles.enumerated()), id: \.offset) { i, b in
                        BubbleView(bubble: b).id(i)
                    }
                }
                .padding(.horizontal, 12).padding(.vertical, 8)
            }
            .onChange(of: bubbles.count) { _, n in if n > 0 { withAnimation { proxy.scrollTo(n - 1, anchor: .bottom) } } }
        }
        .navigationTitle(agent.name)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                NavigationLink { VoiceScreen(hub: hub, agent: agent, host: host) } label: { Label("Voice", systemImage: "waveform") }
                    .accessibilityIdentifier("chat.voice")
            }
            ToolbarItem(placement: .topBarTrailing) {
                NavigationLink { TerminalScreen(host: host, command: hub.attachCommand(agent.address)) } label: {
                    Label("Terminal", systemImage: "terminal")
                }
            }
        }
        .task {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }

    private func load() async {
        guard let h = hub.hub else { return }
        do { bubbles = try await h.transcript(address: agent.address, limit: 80); error = nil }
        catch { self.error = TerminalController.describe(error) }
    }
}

private struct BubbleView: View {
    let bubble: Bubble

    /// Markdown for readability, but transcript text is untrusted: links are rendered as plain
    /// text so nothing in it can be tapped.
    static func inert(_ s: String) -> AttributedString {
        guard var a = try? AttributedString(markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) else {
            return AttributedString(s)
        }
        for run in a.runs where run.link != nil { a[run.range].link = nil }
        return a
    }

    var body: some View {
        switch bubble.kind {
        case .tool:
            Label(bubble.text, systemImage: "wrench.and.screwdriver")
                .font(.caption.monospaced()).foregroundStyle(Theme.dim).lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 6)
        case .user:
            HStack {
                Spacer(minLength: 40)
                Text(bubble.text).padding(10).background(Theme.accent.opacity(0.85), in: .rect(cornerRadius: 16))
                    .foregroundStyle(.black).textSelection(.enabled)
            }
        case .assistant:
            HStack {
                Text(Self.inert(bubble.text)).padding(10)
                    .background(Color(.secondarySystemBackground), in: .rect(cornerRadius: 16)).textSelection(.enabled)
                Spacer(minLength: 40)
            }
        }
    }
}

/// Deep-link entry: connects its own hub, then shows the agent's chat.
struct ChatRoot: View {
    @Environment(HostStore.self) private var store
    @Environment(HostConnections.self) private var connections
    let host: Host
    let address: String
    @State private var hub: HubController?

    var body: some View {
        Group {
            if let hub, let a = hub.agents.first(where: { $0.address == address }) { ChatView(hub: hub, agent: a, host: host) }
            else { ProgressView("Connecting…") }
        }
        .task {
            if hub == nil { hub = connections.hub(for: host, store: store) }
            await hub?.startIfNeeded()
        }
    }
}
