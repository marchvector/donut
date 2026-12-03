import SwiftUI

/// One-tap answers for a blocked agent (issue #8): the prompt on its screen, parsed in Rust, as
/// buttons. Tapping sends the matching keys; options that grant a lasting permission ask a second
/// time. When the parse is unsure there are no buttons, only "Open terminal".
/// Used on Needs-you rows, in the chat view, and anywhere else an agent is shown (Focus).
struct PromptAnswers: View {
    let hub: HubController
    let agent: AgentRow
    let host: Host
    /// Compact: Needs-you rows (no body, short labels).
    var compact = false

    @State private var prompt: BlockedPrompt?
    @State private var loaded = false
    @State private var sending = false
    @State private var sent = false
    @State private var note: String?
    @State private var confirming: PromptChoice?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let prompt {
                if let t = prompt.title, !compact { Text(verbatim: t).font(.caption.bold()).foregroundStyle(Theme.dim) }
                Text(verbatim: prompt.question).font(compact ? .footnote : .subheadline).lineLimit(compact ? 2 : nil)
                if !compact, !prompt.body.isEmpty {
                    Text(verbatim: prompt.body.joined(separator: "\n")).font(Theme.monoSmall).lineLimit(8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(6).background(Color(.secondarySystemBackground), in: .rect(cornerRadius: 6))
                }
                ForEach(prompt.options.filter(\.answerable), id: \.n) { o in choiceButton(o, prompt) }
                if prompt.options.contains(where: { !$0.answerable }) { openTerminal("Type an answer in the terminal") }
            } else if loaded, !sent {
                openTerminal("Open terminal to answer")
            } else {
                ProgressView().controlSize(.small)
            }
            if let note { Text(note).font(.caption).foregroundStyle(Theme.dim) }
        }
        .buttonStyle(.borderless)
        .disabled(sending)
        .task(id: "\(agent.address)|\(agent.turn)|\(agent.blocked)|\(agent.statusMs ?? 0)") { await load() }
        .confirmationDialog(confirming.map { "\"\($0.label)\" keeps applying after this prompt." } ?? "",
                            isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }),
                            titleVisibility: .visible) {
            if let o = confirming, let p = prompt {
                Button("Yes, \(o.label)", role: .destructive) { Task { await send(o, p, confirmed: true) } }
            }
            Button("Cancel", role: .cancel) { confirming = nil }
        }
    }

    private func choiceButton(_ o: PromptChoice, _ p: BlockedPrompt) -> some View {
        Button {
            if o.lasting { confirming = o } else { Task { await send(o, p, confirmed: false) } }
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text("\(o.n)").font(.caption.monospaced()).foregroundStyle(Theme.dim)
                VStack(alignment: .leading, spacing: 1) {
                    Text(verbatim: o.label).lineLimit(compact ? 1 : 3)
                    if let d = o.detail, !compact { Text(verbatim: d).font(.caption).foregroundStyle(Theme.dim) }
                }
                Spacer(minLength: 0)
                if o.lasting { Image(systemName: "exclamationmark.shield").foregroundStyle(.orange) }
            }
            .padding(.vertical, 6).padding(.horizontal, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background((o.lasting ? Color.orange : Theme.accent).opacity(0.15), in: .rect(cornerRadius: 8))
        }
        .accessibilityIdentifier("answer-\(agent.address)-\(o.n)")
    }

    private func openTerminal(_ title: String) -> some View {
        NavigationLink { TerminalScreen(host: host, command: hub.attachCommand(agent.address)) } label: {
            Label(title, systemImage: "terminal").font(.footnote)
        }
    }

    private func load() async {
        sent = false
        guard agent.blocked, let h = hub.hub else { prompt = nil; loaded = true; return }
        prompt = (try? await h.readPrompt(address: agent.address)) ?? nil
        loaded = true
    }

    private func send(_ o: PromptChoice, _ p: BlockedPrompt, confirmed: Bool) async {
        confirming = nil
        guard let h = hub.hub else { return }
        sending = true
        defer { sending = false }
        do {
            try await h.answerPrompt(address: agent.address, fingerprint: p.fingerprint, n: o.n, confirmedLasting: confirmed)
            note = "Sent \"\(o.label)\""
            prompt = nil
            sent = true
        } catch {
            note = TerminalController.describe(error)
            await load()
        }
    }
}
