import SwiftUI
import UIKit

/// Hands-free conversation with one agent (#13): Claude's new replies are read aloud from the
/// transcript, and you dictate the next prompt. Push-to-talk (tap the mic) or auto-listen (the mic
/// reopens after each reply). Nothing reaches the agent until you say "send" (confirmed with
/// "yes" in auto-listen) or tap Send. The core decides what each utterance means
/// (`VoiceSession`), so both phones behave the same.
struct VoiceScreen: View {
    @Environment(HostStore.self) private var store
    @Environment(SessionStore.self) private var sessions
    let hub: HubController
    let agent: AgentRow
    let host: Host

    @AppStorage("donut.voice.autoListen") private var autoListen = false
    @State private var voice = VoiceSession(confirm: false)
    @State private var dictation = Dictation()
    @State private var speaker = Speaker()
    @State private var draft = ""
    @State private var lastReply = ""
    @State private var status: String?
    @State private var confirming = false
    @State private var silence: Task<Void, Never>?

    var body: some View {
        VStack(spacing: 16) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if !lastReply.isEmpty {
                        Label("Last reply", systemImage: speaker.isSpeaking ? "speaker.wave.2.fill" : "speaker.wave.2")
                            .font(.caption).foregroundStyle(Theme.dim)
                        Text(lastReply).font(.callout).textSelection(.enabled)
                    } else {
                        Text("New replies from \(agent.name) are read aloud here.").font(.callout).foregroundStyle(Theme.dim)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding()
            }
            .frame(maxHeight: .infinity)

            if dictation.isListening || !dictation.partial.isEmpty {
                HStack(alignment: .top) {
                    Image(systemName: "waveform").symbolEffect(.variableColor.iterative, isActive: dictation.isListening)
                    Text(dictation.partial.isEmpty ? "Listening…" : dictation.partial).foregroundStyle(.secondary)
                    Spacer()
                }
                .font(.callout).padding(.horizontal)
            }
            if confirming { Text("Say \"yes\" to send, \"no\" to keep editing.").font(.footnote).foregroundStyle(.orange) }
            if case .denied(let why) = dictation.state { Text(why).font(.footnote).foregroundStyle(.orange) }
            if case .failed(let why) = dictation.state { Text(why).font(.footnote).foregroundStyle(.orange) }
            else if !dictation.available { Text(Dictation.unavailableMessage).font(.footnote).foregroundStyle(.orange) }
            if let status { Text(status).font(.footnote).foregroundStyle(Theme.dim) }

            TextField("Your message (say \"send\" to send it)", text: Binding(get: { draft }, set: { draft = $0; voice.setDraft(text: $0); confirming = false }), axis: .vertical)
                .lineLimit(2...6).textFieldStyle(.roundedBorder).padding(.horizontal)
                .accessibilityIdentifier("voice.draft")

            HStack(spacing: 24) {
                Button { speaker.stop(); if let t = voice.lastSpoken() { speaker.say(t) } } label: { Image(systemName: "arrow.counterclockwise") }
                    .disabled(lastReply.isEmpty).accessibilityLabel("Repeat")
                Button { Task { await talk() } } label: {
                    Image(systemName: dictation.isListening ? "stop.circle.fill" : "mic.circle.fill").font(.system(size: 64))
                }
                .tint(dictation.isListening ? .red : Theme.accent)
                .disabled(!dictation.available)
                .accessibilityLabel(dictation.isListening ? "Stop" : "Talk")
                .accessibilityIdentifier("voice.talk")
                Button { tapSend() } label: { Image(systemName: "arrow.up.circle.fill").font(.title) }
                    .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .accessibilityLabel("Send").accessibilityIdentifier("voice.send")
            }
            Toggle("Auto-listen", isOn: $autoListen).padding(.horizontal).accessibilityIdentifier("voice.auto")
        }
        .padding(.bottom)
        .navigationTitle("Voice · \(agent.name)")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button { speaker.stop() } label: { Image(systemName: "speaker.slash") }.accessibilityLabel("Quiet")
            }
        }
        .onAppear {
            UIApplication.shared.isIdleTimerDisabled = true
            voice.setConfirm(confirm: autoListen)
            dictation.onFinal = { said in handle(voice.hear(utterance: said)) }
            _ = terminal() // start connecting, so Send is instant
        }
        .onDisappear {
            UIApplication.shared.isIdleTimerDisabled = false
            silence?.cancel()
            dictation.stop()
            speaker.stop()
        }
        .onChange(of: autoListen) { _, on in
            voice.setConfirm(confirm: on)
            confirming = voice.isConfirming()
            if !on { dictation.stop() }
        }
        .onChange(of: dictation.isListening) { _, listening in speaker.hold = listening }
        .onChange(of: dictation.partial) { _, p in
            // In auto-listen, a pause ends the utterance (push-to-talk ends on the button).
            silence?.cancel()
            guard autoListen, dictation.isListening, !p.isEmpty else { return }
            silence = Task {
                try? await Task.sleep(for: .seconds(1.6))
                if !Task.isCancelled { dictation.stop() }
            }
        }
        .task { await poll() }
        .task { await autoListenLoop() }
    }

    // MARK: listening

    private func talk() async {
        if dictation.isListening { dictation.stop(); return }
        speaker.stop()
        await dictation.start()
    }

    /// Reopens the mic whenever auto-listen is on and nothing is being said or heard.
    private func autoListenLoop() async {
        while !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(400))
            guard autoListen, dictation.state == .idle, !speaker.isBusy else { continue }
            await dictation.start()
        }
    }

    // MARK: replies

    private func poll() async {
        while !Task.isCancelled {
            if let h = hub.hub, let bubbles = try? await h.transcript(address: agent.address, limit: 40) {
                let said = voice.observe(bubbles: bubbles)
                if let last = said.last { lastReply = last }
                if !said.isEmpty, dictation.isListening, dictation.partial.isEmpty {
                    dictation.stop() // nothing said yet: let the reply through, auto-listen reopens after
                }
                said.forEach(speaker.say)
            }
            try? await Task.sleep(for: .seconds(3))
        }
    }

    // MARK: actions

    private func handle(_ action: VoiceAction) {
        status = nil
        switch action {
        case .draft(let text): draft = text
        case .confirm(let prompt, _): speaker.say(prompt)
        case .send(let text): deliver(text)
        case .cleared: draft = ""; speaker.say("Cleared.")
        case .quiet: speaker.stop()
        case .say(let text): speaker.say(text)
        case .stopListening: autoListen = false; speaker.say("Push to talk.")
        case .noOp(let reason): if !reason.isEmpty { status = reason; speaker.say(reason) }
        }
        confirming = voice.isConfirming()
    }

    private func tapSend() {
        voice.setDraft(text: draft)
        if let text = voice.takeForSend() { deliver(text) }
    }

    /// The agent's terminal (`hc attach`), shared with the Terminal screen.
    private func terminal() -> TerminalController {
        let id = host.id
        return sessions.open(host: host, command: hub.attachCommand(agent.address)) { [store] pin in store.setPin(pin, for: id) }.controller
    }

    private func deliver(_ text: String) {
        let c = terminal()
        guard case .live = c.phase else {
            // Keep the words: put them back so nothing is lost, and say why.
            voice.setDraft(text: text); draft = text
            status = "The agent's terminal isn't connected yet; try again in a moment."
            speaker.say("Not sent. The terminal isn't connected.")
            return
        }
        c.paste(text)
        c.key(.enter)
        draft = ""
        status = "Sent."
        speaker.say("Sent.")
    }
}
