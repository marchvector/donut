import SwiftUI

/// Focus mode: the pinned agent full screen. Pin from any agent row (Pin in its menu or swipe);
/// the pin is saved, so this view comes back after a relaunch.
struct FocusScreen: View {
    let hub: HubController
    let host: Host
    private var pins: FocusPins { .shared }

    var body: some View {
        Group {
            if let p = pins.pin, p.hostId == host.id {
                FocusPanel(hub: hub, host: host, address: p.address, name: p.name)
                    .id(p.address)
            } else {
                ContentUnavailableView("Nothing pinned", systemImage: "pin.slash",
                                       description: Text("Pin an agent from its row to keep it here."))
            }
        }
        .navigationTitle("Focus")
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// Deep-link and relaunch entry: connects its own hub, then shows the pinned agent.
struct FocusRoot: View {
    @Environment(HostStore.self) private var store
    @Environment(HostConnections.self) private var connections
    let host: Host
    @State private var hub: HubController?

    var body: some View {
        Group {
            if let hub, hub.phase == .live { FocusScreen(hub: hub, host: host) }
            else if case .failed(let why)? = hub?.phase { ContentUnavailableView("Can't connect", systemImage: "wifi.exclamationmark", description: Text(why)) }
            else if case .noHc(let why)? = hub?.phase { ContentUnavailableView("No herdr", systemImage: "terminal", description: Text(why)) }
            else { ProgressView("Connecting…") }
        }
        .task {
            if hub == nil { hub = connections.hub(for: host, store: store) }
            await hub?.startIfNeeded()
        }
    }
}

/// One agent, full height: status, its conversation (or screen when hc doesn't know its Claude
/// session), one-tap answers while it's blocked, and a quick-reply bar that types into its
/// terminal through hc. Used by the pinned focus view and the `focus` layout style.
struct FocusPanel: View {
    let hub: HubController
    let host: Host
    let address: String
    let name: String
    private var pins: FocusPins { .shared }

    @State private var bubbles: [Bubble] = []
    @State private var screen = ""
    @State private var readError: String?
    @State private var choices: [FocusChoice] = []
    @State private var draft = ""
    @State private var note: String?
    @State private var busy = false
    @State private var forceText: String?
    @State private var dictation = Dictation()
    @State private var snippets = SnippetStore()
    @FocusState private var typing: Bool

    /// The agent now (follows hub events; the pin may have moved to a new address).
    private var row: AgentRow? {
        _ = hub.agents
        return hub.hub?.pinned(address: address, name: name)
    }

    var body: some View {
        let a = row
        VStack(spacing: 0) {
            header(a)
            Divider()
            conversation(a)
            if a?.blocked == true, !choices.isEmpty { answers(a!) }
            if let note { Text(note).font(.footnote).foregroundStyle(.orange).padding(.horizontal, 12).padding(.top, 6) }
            if a != nil && a?.state != "finished" && a?.state != "lost" { replyBar(a!) }
        }
        .task(id: a?.address) {
            while !Task.isCancelled {
                await load(a)
                try? await Task.sleep(for: .seconds(3))
            }
        }
        .task(id: revision(a)) { await loadChoices(a) }
        .onChange(of: a.map { [$0.address, $0.name] }, initial: true) { _, new in
            if let new { pins.follow(host: host.id, from: address, to: new[0], name: new[1]) }
        }
        .onAppear {
            dictation.onFinal = { said in
                draft += (draft.isEmpty || draft.hasSuffix(" ") || draft.hasSuffix("\n") ? "" : " ") + said
            }
        }
        .onDisappear { dictation.stop() }
        .confirmationDialog("Send anyway?", isPresented: Binding(get: { forceText != nil }, set: { if !$0 { forceText = nil } }),
                            titleVisibility: .visible) {
            Button("Send anyway") { if let t = forceText, let a { Task { await send(t, a, force: true) } }; forceText = nil }
            Button("Cancel", role: .cancel) { forceText = nil }
        } message: {
            Text("It's waiting on a question. What you type may answer it.")
        }
    }

    private func revision(_ a: AgentRow?) -> String {
        guard let a else { return "" }
        return "\(a.address)|\(a.state)|\(a.turn)|\(a.statusMs ?? 0)"
    }

    // MARK: pieces

    private func header(_ a: AgentRow?) -> some View {
        HStack(spacing: 10) {
            Circle().fill(LayoutCardView.color(a?.state ?? "lost")).frame(width: 10, height: 10)
            VStack(alignment: .leading, spacing: 2) {
                Text(a?.name ?? name).font(.headline).lineLimit(1)
                Text(a.map(Self.subtitle) ?? "Not running on this host now").font(.caption).foregroundStyle(Theme.dim).lineLimit(2)
            }
            Spacer()
            if let a {
                NavigationLink { TerminalScreen(host: host, command: hub.attachCommand(a.address)) } label: {
                    Image(systemName: "terminal")
                }
                .accessibilityLabel("Terminal")
            }
            Button {
                pins.toggle(host: host.id, address: a?.address ?? address, name: a?.name ?? name)
            } label: {
                Image(systemName: pins.isPinned(host: host.id, address: a?.address ?? address) ? "pin.fill" : "pin")
            }
            .accessibilityLabel(pins.isPinned(host: host.id, address: a?.address ?? address) ? "Unpin" : "Pin")
            .accessibilityIdentifier("focus.pin")
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }

    @ViewBuilder private func conversation(_ a: AgentRow?) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 8) {
                    if let readError { Text(readError).font(.footnote).foregroundStyle(Theme.dim).padding() }
                    if a?.hasTranscript == true {
                        ForEach(Array(bubbles.enumerated()), id: \.offset) { i, b in BubbleView(bubble: b).id(i) }
                    } else {
                        Text(screen).font(Theme.monoSmall).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                    }
                    Color.clear.frame(height: 1).id("end")
                }
                .padding(.horizontal, 12).padding(.vertical, 8)
            }
            .scrollDismissesKeyboard(.interactively)
            .onChange(of: bubbles.count) { _, _ in withAnimation { proxy.scrollTo("end", anchor: .bottom) } }
            .onChange(of: screen) { _, _ in proxy.scrollTo("end", anchor: .bottom) }
        }
    }

    private func answers(_ a: AgentRow) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(a.message.flatMap { $0.isEmpty ? nil : $0 } ?? "It needs an answer").font(.subheadline.weight(.semibold)).lineLimit(3)
            ForEach(choices, id: \.key) { c in
                Button { Task { await answer(c, a) } } label: {
                    HStack {
                        Text(c.key).font(.callout.monospacedDigit()).foregroundStyle(Theme.dim)
                        Text(c.label).multilineTextAlignment(.leading)
                        Spacer()
                        if c.selected { Image(systemName: "chevron.left").foregroundStyle(Theme.dim) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .buttonStyle(.bordered).disabled(busy)
                .accessibilityIdentifier("focus.answer.\(c.key)")
            }
        }
        .padding(12)
        .background(.orange.opacity(0.12))
    }

    private func replyBar(_ a: AgentRow) -> some View {
        VStack(spacing: 6) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    Menu {
                        Button("Esc (stop)") { Task { await press("esc", a) } }
                        Button("Enter") { Task { await press("enter", a) } }
                        Button("Ctrl+C") { Task { await press("ctrl+c", a) } }
                    } label: { Image(systemName: "keyboard") }
                    .buttonStyle(.bordered)
                    ForEach(snippets.items, id: \.self) { s in
                        Button(s) { draft += s }.lineLimit(1).buttonStyle(.bordered)
                            .contextMenu { Button("Send now", systemImage: "arrow.up.circle") { Task { await send(s, a, force: false) } } }
                    }
                }
                .padding(.horizontal, 12)
            }
            if dictation.isListening || !dictation.partial.isEmpty {
                Text(dictation.partial.isEmpty ? "Listening…" : dictation.partial).font(.callout).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12)
            }
            if case .denied(let why) = dictation.state { Text(why).font(.footnote).foregroundStyle(.orange) }
            HStack(alignment: .bottom, spacing: 8) {
                Button { Task { await dictation.toggle() } } label: {
                    Image(systemName: dictation.isListening ? "stop.circle.fill" : "mic.fill").font(.title3)
                }
                .tint(dictation.isListening ? .red : Theme.accent)
                .accessibilityLabel(dictation.isListening ? "Stop dictation" : "Dictate")
                TextField("Reply to \(a.name)…", text: $draft, axis: .vertical)
                    .lineLimit(1...5).focused($typing).textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier("focus.reply")
                Button { Task { await send(draft, a, force: false) } } label: {
                    Image(systemName: busy ? "hourglass" : "arrow.up.circle.fill").font(.title2)
                }
                .disabled(busy || draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityLabel("Send").accessibilityIdentifier("focus.send")
            }
            .padding(.horizontal, 12).padding(.bottom, 8)
        }
        .padding(.top, 6)
        .background(.bar)
    }

    // MARK: actions

    private func load(_ a: AgentRow?) async {
        guard let h = hub.hub, let a else { return }
        do {
            if a.hasTranscript { bubbles = try await h.transcript(address: a.address, limit: 80) }
            else { screen = Self.trimmed(try await h.readScreen(address: a.address, lines: 60)) }
            readError = nil
        } catch { readError = TerminalController.describe(error) }
    }

    private func loadChoices(_ a: AgentRow?) async {
        guard let h = hub.hub, let a, a.blocked else { choices = []; return }
        choices = (try? await h.choices(address: a.address)) ?? []
    }

    private func send(_ text: String, _ a: AgentRow, force: Bool) async {
        guard let h = hub.hub else { return }
        busy = true; defer { busy = false }
        dictation.stop()
        do {
            _ = try await h.sendReply(address: a.address, text: text, force: force)
            if text == draft { draft = "" }
            note = nil
            await load(a)
        } catch DonutError.Network(let why) where !force && a.blocked {
            note = why
            forceText = text
        } catch {
            note = TerminalController.describe(error)
        }
    }

    private func answer(_ c: FocusChoice, _ a: AgentRow) async {
        guard let h = hub.hub else { return }
        busy = true; defer { busy = false }
        do { try await h.answer(address: a.address, key: c.key, label: c.label); note = nil; choices = [] }
        catch { note = TerminalController.describe(error); await loadChoices(a) }
    }

    private func press(_ key: String, _ a: AgentRow) async {
        guard let h = hub.hub else { return }
        do { try await h.pressKey(address: a.address, key: key); note = nil } catch { note = TerminalController.describe(error) }
    }

    static func subtitle(_ a: AgentRow) -> String {
        var s = a.blocked ? "blocked · \(a.blockedKind ?? "needs input")" : a.state
        if let m = a.message, !m.isEmpty { s += " · \(m)" }
        return s
    }

    static func trimmed(_ text: String) -> String {
        var lines = text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        while let l = lines.last, l.trimmingCharacters(in: .whitespaces).isEmpty { lines.removeLast() }
        return lines.joined(separator: "\n")
    }
}

/// The `focus` layout style: the layout's agents one at a time, swiped like pages, the pinned
/// agent first.
struct FocusLayoutView: View {
    let hub: HubController
    let host: Host
    let view: LayoutView
    @State private var page = ""

    private var items: [LayoutItem] {
        var all = view.groups.flatMap(\.items)
        if let p = FocusPins.shared.pin, p.hostId == host.id, let i = all.firstIndex(where: { $0.address == p.address }) {
            all.insert(all.remove(at: i), at: 0)
        }
        return all
    }

    var body: some View {
        let items = items
        if items.isEmpty {
            ContentUnavailableView("Nothing here", systemImage: "checkmark.circle",
                                   description: Text(view.problem ?? "Nothing matches this layout right now."))
        } else {
            TabView(selection: $page) {
                ForEach(items, id: \.address) { i in
                    FocusPanel(hub: hub, host: host, address: i.address, name: i.name).tag(i.address)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: items.count > 1 ? .always : .never))
            .indexViewStyle(.page(backgroundDisplayMode: .always))
            .onAppear { if !items.contains(where: { $0.address == page }) { page = items[0].address } }
        }
    }
}
