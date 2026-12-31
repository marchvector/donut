import Foundation
import Observation

/// One run of a guided setup action (#78): the plan the core made for this host (exact commands),
/// the person's inputs, and the steps' streamed output, device code and results. Rust rebuilds each
/// step from the action and the facts, so nothing but the plan's own commands can run. Secret
/// inputs live only here and are cleared as soon as the run ends; nothing is saved.
@MainActor @Observable
final class SetupRun {
    enum Phase: Equatable {
        case editing
        case running(step: Int)
        case rechecking
        case finished(ok: Bool)
    }

    let plan: SetupPlan
    /// The facts the plan was made from (handed back with each step).
    let facts: HostFacts?
    var values: [String: String] = [:]
    private(set) var phase: Phase = .editing
    private(set) var lines: [String] = []
    private(set) var deviceCode: String?
    private(set) var results: [Int: SetupStepResult] = [:]
    /// The first input the core refused: its key and why.
    private(set) var inputProblem: (key: String, why: String)?
    /// Why the run stopped, when it did not finish.
    private(set) var problem: String?

    @ObservationIgnored private var observer: RunObserver?
    @ObservationIgnored private var task: Task<Void, Never>?

    /// Most lines kept on screen (the core already caps each step's output).
    static let maxLines = 2000

    init(action: String, facts: HostFacts?) {
        self.facts = facts
        plan = setupPlan(action: action, facts: facts)
        for i in plan.inputs { values[i.key] = i.defaultValue ?? "" }
    }

    var isRunning: Bool { if case .running = phase { true } else { phase == .rechecking } }
    var sudoWantsPassword: Bool { results.values.contains { $0.sudoWantsPassword } }

    /// The inputs as the core takes them.
    private var inputValues: [SetupInputValue] {
        plan.inputs.map { SetupInputValue(key: $0.key, value: values[$0.key] ?? "") }
    }

    /// Check the inputs with the core; false (and `inputProblem` set) when one is refused.
    func checkInputs() -> Bool {
        if let bad = setupCheckInputs(action: plan.action, facts: facts, inputs: inputValues) {
            inputProblem = (bad.key, bad.value)
            return false
        }
        inputProblem = nil
        return true
    }

    /// Run every step in order on `ssh`, stopping at the first that fails, then probe the host
    /// again through `modules`.
    func start(ssh: SshSession, modules: ModulesController) {
        guard !isRunning, checkInputs() else { return }
        lines = []
        results = [:]
        deviceCode = nil
        problem = nil
        let obs = RunObserver(self)
        observer = obs
        let inputs = inputValues
        task = Task { [weak self] in
            guard let self else { return }
            var ok = true
            for i in plan.steps.indices {
                phase = .running(step: i)
                append(["$ \(plan.steps[i].title)"])
                do {
                    let r = try await ssh.runSetupStep(action: plan.action, facts: facts, step: UInt32(i), inputs: inputs, observer: obs)
                    results[i] = r
                    if !r.ok {
                        ok = false
                        problem = Self.describe(r)
                        break
                    }
                } catch {
                    ok = false
                    problem = TerminalController.describe(error)
                    break
                }
            }
            clearSecrets()
            phase = .rechecking
            await modules.reprobe()
            phase = .finished(ok: ok)
        }
    }

    func cancel() {
        observer?.cancel()
    }

    /// Drop every secret the person typed (the run is over, or the screen went away).
    func clearSecrets() {
        for i in plan.inputs where i.kind == .secret { values[i.key] = "" }
    }

    fileprivate func append(_ new: [String]) {
        lines.append(contentsOf: new)
        if lines.count > Self.maxLines { lines.removeFirst(lines.count - Self.maxLines) }
    }

    fileprivate func gotDeviceCode(_ code: String) {
        deviceCode = code
    }

    static func describe(_ r: SetupStepResult) -> String {
        if r.cancelled { return "Stopped." }
        if r.timedOut { return "The host took too long; the command was stopped." }
        if r.sudoWantsPassword { return "sudo on the host wants a password, which donut never sends. Run the command in the host's Shell instead." }
        if let c = r.exitCode { return "The command failed (exit status \(c))." }
        return "The connection closed before the command finished."
    }

    /// The only page the device-code step opens (the core hands back GitHub's own).
    nonisolated static let deviceURL = URL(string: "https://github.com/login/device")!
}

/// The core's callbacks, on a core thread: hopped to the main actor. The cancel flag is read there.
private final class RunObserver: SetupObserver, @unchecked Sendable {
    private weak var owner: SetupRun?
    private let lock = NSLock()
    private var cancelled = false

    @MainActor init(_ o: SetupRun) { owner = o }

    func cancel() { lock.lock(); cancelled = true; lock.unlock() }

    func onOutput(lines: [String]) {
        DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.append(lines) } }
    }

    func onDeviceCode(code: String, url: String) {
        // Only GitHub's page is ever opened; the code is shown as the core cleaned it.
        guard url == SetupRun.deviceURL.absoluteString else { return }
        DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.gotDeviceCode(code) } }
    }

    func isCancelled() -> Bool { lock.lock(); defer { lock.unlock() }; return cancelled }
}
