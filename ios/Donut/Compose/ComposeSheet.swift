import SwiftUI

/// Saved prompts and commands, inserted with one tap.
@Observable
final class SnippetStore {
    private static let key = "donut.snippets.v1"
    var items: [String] { didSet { UserDefaults.standard.set(items, forKey: Self.key) } }

    init() {
        items = UserDefaults.standard.stringArray(forKey: Self.key)
            ?? ["/compact", "/clear", "Continue.", "Run the tests and fix what fails.", "git status"]
    }

    func add(_ s: String) {
        let s = s.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty, !items.contains(s) else { return }
        items.insert(s, at: 0)
    }
}

/// Write (or dictate) a prompt with the native keyboard — autocorrect, multi-line, emoji — then
/// send it to the terminal. Built for talking to agents from a phone.
struct ComposeSheet: View {
    let controller: TerminalController
    @Environment(\.dismiss) private var dismiss
    @State private var text = ""
    @State private var dictation = Dictation()
    @State private var snippets = SnippetStore()
    @FocusState private var focused: Bool

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                ZStack(alignment: .topLeading) {
                    TextEditor(text: $text)
                        .focused($focused)
                        .accessibilityIdentifier("compose.text")
                        .font(.body)
                        .scrollContentBackground(.hidden)
                        .padding(8)
                    if text.isEmpty && dictation.partial.isEmpty {
                        Text("Message for the terminal…").foregroundStyle(.tertiary).padding(16).allowsHitTesting(false)
                    }
                }
                if dictation.isListening || !dictation.partial.isEmpty {
                    HStack(alignment: .top) {
                        Image(systemName: "waveform").symbolEffect(.variableColor.iterative, isActive: dictation.isListening)
                        Text(dictation.partial.isEmpty ? "Listening…" : dictation.partial).foregroundStyle(.secondary)
                        Spacer()
                    }
                    .font(.callout).padding(.horizontal, 16).padding(.vertical, 8)
                    .background(.thinMaterial)
                }
                if text.contains("\n") && !(controller.terminal?.bracketedPaste() ?? true) {
                    note("This terminal runs each line on Send. Insert joins them into one line.")
                }
                if case .denied(let why) = dictation.state { note(why) }
                if case .failed(let why) = dictation.state { note(why) } else if !dictation.available { note(Dictation.unavailableMessage) }
                snippetBar
                // In the content (not a bottom toolbar), so the keyboard never covers Send.
                HStack {
                    Button { Task { await dictation.toggle() } } label: {
                        Label(dictation.isListening ? "Stop" : "Dictate", systemImage: dictation.isListening ? "stop.circle.fill" : "mic.fill")
                    }
                    .tint(dictation.isListening ? .red : Theme.accent)
                    .disabled(!dictation.available)
                    Spacer()
                    Button("Insert") { deliver(enter: false) }.disabled(text.isEmpty).accessibilityIdentifier("compose.insert")
                    Button { deliver(enter: true) } label: { Label("Send", systemImage: "arrow.up.circle.fill") }
                        .buttonStyle(.borderedProminent).disabled(text.isEmpty)
                        .accessibilityIdentifier("compose.send")
                }
                .padding(.horizontal, 16).padding(.bottom, 8)
            }
            .navigationTitle("Compose")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dictation.stop(); dismiss() } }
            }
            .onAppear {
                focused = true
                dictation.onFinal = { said in
                    text += (text.isEmpty || text.hasSuffix(" ") || text.hasSuffix("\n") ? "" : " ") + said
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    private var snippetBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                Button { snippets.add(text) } label: { Image(systemName: "bookmark") }
                    .disabled(text.isEmpty).buttonStyle(.bordered)
                ForEach(snippets.items, id: \.self) { s in
                    Button(s) { text += s }
                        .lineLimit(1).buttonStyle(.bordered)
                        .contextMenu { Button("Remove", role: .destructive) { snippets.items.removeAll { $0 == s } } }
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
        }
    }

    private func note(_ s: String) -> some View {
        Text(s).font(.footnote).foregroundStyle(.orange).padding(.horizontal, 16).padding(.vertical, 6)
    }

    private func deliver(enter: Bool) {
        dictation.stop()
        if enter {
            controller.paste(text)
            controller.key(.enter)
        } else {
            controller.insert(text)
        }
        dismiss()
    }
}
