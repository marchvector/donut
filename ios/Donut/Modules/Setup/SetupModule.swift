import SwiftUI

/// Host setup (#78): what this host is missing for the modules that are on (and the notifier,
/// for push), each with a guided setup action. Opened with `action` (a module's Set up), it goes
/// straight to that action's flow. Every command is shown exactly before it runs; sudo asks twice;
/// output streams in; then the host is checked again. Only offered on a full-shell key: a host
/// that never answered the probe gets an explanation instead.
struct SetupModule: View {
    let ctx: ModuleContext
    /// The action a Set up button asked for, if any.
    var action: String?

    var body: some View {
        if let action {
            SetupFlowView(ctx: ctx, action: action)
        } else {
            SetupList(ctx: ctx)
        }
    }
}

/// Everything Host setup offers for this host.
private struct SetupList: View {
    let ctx: ModuleContext

    var body: some View {
        let modules = ctx.modules
        let suggestions = setupSuggestions(statuses: modules.statuses, facts: modules.facts)
        VStack(alignment: .leading, spacing: 12) {
            Text("Host setup").font(.headline)
            if modules.facts == nil {
                Text(modules.probing ? "Checking the host…" : "Guided setup needs a full-shell key and a host check: connect to the host first.")
                    .font(.subheadline).foregroundStyle(Theme.dim)
                    .accessibilityIdentifier("setup.not-offered")
            } else if suggestions.isEmpty {
                Label("Nothing to set up: every module that's on has what it needs.", systemImage: "checkmark.circle")
                    .font(.subheadline)
                    .accessibilityIdentifier("setup.nothing")
            }
            ForEach(suggestions, id: \.action) { s in
                NavigationLink {
                    SetupFlowView(ctx: ctx, action: s.action)
                } label: {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(s.title).font(.subheadline.weight(.semibold))
                        Text(s.reason).font(.caption).foregroundStyle(Theme.dim)
                        if !s.modules.isEmpty {
                            Text("For " + s.modules.compactMap { ModulesController.spec($0)?.title }.joined(separator: ", "))
                                .font(.caption2).foregroundStyle(Theme.dim)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .accessibilityIdentifier("setup.suggestion.\(s.action)")
            }
            Button {
                Task { await modules.reprobe() }
            } label: {
                HStack { Text("Check again"); if modules.probing { ProgressView() } }
            }
            .disabled(modules.probing)
            .accessibilityIdentifier("setup.recheck")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
    }
}

/// One setup action: its exact commands, its inputs, Run (confirmed; sudo confirmed again), the
/// streamed output and device code, the result and the re-check.
struct SetupFlowView: View {
    let ctx: ModuleContext
    let action: String
    @State private var run: SetupRun?
    @State private var confirming = false
    @State private var confirmingSudo = false
    @Environment(\.openURL) private var openURL

    var body: some View {
        ScrollView {
            if let run { content(run) } else { ProgressView() }
        }
        .navigationTitle("Host setup")
        .onAppear { if run == nil { run = SetupRun(action: action, facts: ctx.modules.facts) } }
        .onDisappear { run?.cancel(); run?.clearSecrets() }
    }

    @ViewBuilder
    private func content(_ run: SetupRun) -> some View {
        let plan = run.plan
        VStack(alignment: .leading, spacing: 14) {
            Text("Action: \(action)").font(Theme.monoSmall).foregroundStyle(Theme.dim)
                .accessibilityIdentifier("module.setup.action")
            Text(plan.title).font(.title3.weight(.semibold)).accessibilityIdentifier("setup.flow.title")
            if let why = plan.unsupported {
                Label(why, systemImage: "info.circle").font(.subheadline)
                    .accessibilityIdentifier("setup.unsupported")
            } else {
                Text(plan.summary).font(.subheadline).foregroundStyle(Theme.dim)
                inputs(run)
                steps(run)
                controls(run)
                if let code = run.deviceCode { deviceCode(code) }
                output(run)
                result(run)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .alert("Run on \(ctx.host.name)?", isPresented: $confirming) {
            Button("Run") {
                if plan.needsSudo { confirmingSudo = true } else { start(run) }
            }
            .accessibilityIdentifier("setup.confirm.run")
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(plan.steps.map(\.command).joined(separator: "\n\n"))
        }
        .alert("This uses sudo", isPresented: $confirmingSudo) {
            Button("Run with sudo", role: .destructive) { start(run) }
                .accessibilityIdentifier("setup.confirm.sudo")
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("It runs as root on \(ctx.host.name) (sudo -n). donut never asks for or sends your password: if sudo wants one, run the command in the host's Shell instead.")
        }
    }

    private func start(_ run: SetupRun) {
        guard let ssh = ctx.modules.session else { return }
        run.start(ssh: ssh, modules: ctx.modules)
    }

    @ViewBuilder
    private func inputs(_ run: SetupRun) -> some View {
        ForEach(run.plan.inputs, id: \.key) { i in
            VStack(alignment: .leading, spacing: 4) {
                Text(i.label + (i.required ? "" : " (optional)")).font(.caption.weight(.semibold))
                let binding = Binding(get: { run.values[i.key] ?? "" }, set: { run.values[i.key] = $0 })
                Group {
                    if i.kind == .secret {
                        SecureField(i.help, text: binding)
                    } else {
                        TextField(i.help, text: binding)
                            .keyboardType(i.kind == .email ? .emailAddress : .URL)
                    }
                }
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                // Not `.password`: that offers to save the token in the phone's keychain (and to
                // fill in a saved password, which would then be sent to the host).
                .textContentType(i.kind == .secret ? .oneTimeCode : nil)
                .font(Theme.mono)
                .textFieldStyle(.roundedBorder)
                .disabled(run.isRunning)
                .accessibilityIdentifier("setup.input.\(i.key)")
                Text(i.help).font(.caption2).foregroundStyle(Theme.dim)
                if let p = run.inputProblem, p.key == i.key {
                    Text("\(i.label): \(p.why)").font(.caption).foregroundStyle(.orange)
                        .accessibilityIdentifier("setup.input.\(i.key).problem")
                }
            }
        }
    }

    @ViewBuilder
    private func steps(_ run: SetupRun) -> some View {
        ForEach(Array(run.plan.steps.enumerated()), id: \.offset) { n, s in
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    stepIcon(run, n)
                    Text("\(n + 1). \(s.title)").font(.subheadline.weight(.semibold))
                    if s.sudo {
                        Text("sudo").font(.caption2.bold()).padding(.horizontal, 5).padding(.vertical, 1)
                            .background(Color.orange.opacity(0.25), in: Capsule())
                            .accessibilityIdentifier("setup.step.\(n).sudo")
                    }
                }
                Text(s.command).font(Theme.monoSmall).textSelection(.enabled)
                    .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 6))
                    .accessibilityIdentifier("setup.step.\(n).command")
                if !s.stdinInputs.isEmpty {
                    let names = s.stdinInputs.compactMap { k in run.plan.inputs.first { $0.key == k }?.label }
                    Text("Sent on stdin, not in the command: " + names.joined(separator: ", "))
                        .font(.caption2).foregroundStyle(Theme.dim)
                }
            }
        }
    }

    @ViewBuilder
    private func stepIcon(_ run: SetupRun, _ n: Int) -> some View {
        if let r = run.results[n] {
            Image(systemName: r.ok ? "checkmark.circle.fill" : "xmark.octagon.fill").foregroundStyle(r.ok ? .green : .red)
        } else if run.phase == .running(step: n) {
            ProgressView().controlSize(.small)
        } else {
            Image(systemName: "circle").foregroundStyle(Theme.dim)
        }
    }

    @ViewBuilder
    private func controls(_ run: SetupRun) -> some View {
        let connected = ctx.modules.session.map { !$0.isClosed() } ?? false
        HStack {
            if case .running = run.phase {
                Button("Stop", role: .destructive) { run.cancel() }
                    .accessibilityIdentifier("setup.cancel")
            } else if run.phase != .rechecking {
                Button {
                    if run.checkInputs() { confirming = true }
                } label: {
                    Label(run.phase == .editing ? "Run" : "Run again", systemImage: "play.fill")
                }
                .buttonStyle(.borderedProminent)
                .disabled(!connected)
                .accessibilityIdentifier("setup.run")
            }
        }
        if !connected {
            Text("Not connected to the host.").font(.caption).foregroundStyle(Theme.dim)
        }
    }

    private func deviceCode(_ code: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Enter this code at github.com/login/device").font(.subheadline)
            Text(code).font(.system(.largeTitle, design: .monospaced).bold()).textSelection(.enabled)
                .accessibilityIdentifier("setup.devicecode")
            HStack {
                Button("Copy", systemImage: "doc.on.doc") { UIPasteboard.general.string = code }
                Button("Open GitHub", systemImage: "safari") { openURL(SetupRun.deviceURL) }
                    .accessibilityIdentifier("setup.devicecode.open")
            }
            .buttonStyle(.bordered)
        }
        .padding()
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.accentColor.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
    }

    @ViewBuilder
    private func output(_ run: SetupRun) -> some View {
        if !run.lines.isEmpty {
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: 1) {
                        ForEach(Array(run.lines.enumerated()), id: \.offset) { n, l in
                            Text(l.isEmpty ? " " : l).font(Theme.monoSmall).id(n)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .textSelection(.enabled)
                }
                .frame(maxHeight: 260)
                .padding(8)
                .background(Color.black.opacity(0.35), in: RoundedRectangle(cornerRadius: 6))
                .onChange(of: run.lines.count) { proxy.scrollTo(run.lines.count - 1, anchor: .bottom) }
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("setup.output")
        }
    }

    @ViewBuilder
    private func result(_ run: SetupRun) -> some View {
        switch run.phase {
        case .rechecking:
            HStack { ProgressView(); Text("Checking the host again…") }
                .accessibilityIdentifier("setup.rechecking")
        case .finished(let ok):
            VStack(alignment: .leading, spacing: 6) {
                if ok {
                    Label("Done.", systemImage: "checkmark.seal").foregroundStyle(.green)
                        .accessibilityIdentifier("setup.result.ok")
                    let still = setupSuggestions(statuses: ctx.modules.statuses, facts: ctx.modules.facts).first { $0.action == action }
                    if still != nil {
                        Text("The host check still asks for this; see the output above.").font(.caption).foregroundStyle(Theme.dim)
                    }
                } else {
                    Label(run.problem ?? "It didn't finish.", systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
                        .accessibilityIdentifier("setup.result.failed")
                    if run.sudoWantsPassword, let cmd = run.plan.steps.first(where: \.sudo)?.command {
                        Button("Copy the command", systemImage: "doc.on.doc") { UIPasteboard.general.string = cmd }
                            .accessibilityIdentifier("setup.sudo.copy")
                    }
                }
                ForEach(setupSuggestions(statuses: ctx.modules.statuses, facts: ctx.modules.facts).filter { $0.action != action }, id: \.action) { next in
                    NavigationLink("Next: \(next.title)") { SetupFlowView(ctx: ctx, action: next.action) }
                        .accessibilityIdentifier("setup.next.\(next.action)")
                }
            }
        default:
            EmptyView()
        }
    }
}
