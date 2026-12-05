import Foundation
import Observation
import UIKit

/// Owns one host's SSH session and terminal; bridges core callbacks to the main thread.
@MainActor @Observable
final class TerminalController {
    enum Phase: Equatable {
        case idle, connecting
        case confirmPin(String)
        case pinMismatch(expected: String, got: String)
        case live
        case ended(String)
        case failed(String)
    }

    private(set) var phase: Phase = .idle
    private(set) var title = ""
    /// Set while mosh hasn't heard from the server (seconds), nil when healthy.
    private(set) var staleSeconds: UInt32?
    /// Non-fatal note to show once (e.g. mosh unavailable, fell back to SSH).
    var notice: String?
    private(set) var isMosh = false
    /// Bumped on every core update; the view redraws when it changes.
    private(set) var frame = 0
    let mods = StickyMods()
    /// The compose sheet (native keyboard + dictation) is open.
    var composing = false
    /// Terminal font size in points; pinch to change, remembered across launches.
    var fontSize: CGFloat = {
        let v = UserDefaults.standard.double(forKey: "donut.fontSize")
        return v > 0 ? v : 13
    }() { didSet { UserDefaults.standard.set(Double(fontSize), forKey: "donut.fontSize") } }

    private(set) var terminal: TerminalSession?
    private var ssh: SshSession?
    private var host: Host
    private let onPin: (String) -> Void
    private var size: (cols: UInt16, rows: UInt16) = (80, 24)

    init(host: Host, onPin: @escaping (String) -> Void) {
        self.host = host
        self.onPin = onPin
    }

    func connect() async {
        guard phase != .connecting, phase != .live else { return }
        phase = .connecting
        do {
            let key = try DeviceKey.loadOrCreate()
            let ssh = try await SshSession.connect(target: host.target, signer: key)
            self.ssh = ssh
            let observer = Observer(self)
            if host.useMosh {
                do {
                    terminal = try await ssh.openMosh(cols: size.cols, rows: size.rows, command: host.startCommand, observer: observer)
                    isMosh = true
                    // mosh carries the session from here; drop the TCP connection.
                    await ssh.disconnect()
                    self.ssh = nil
                } catch DonutError.Network(let why) {
                    notice = "mosh unavailable, using SSH: \(why)"
                }
            }
            if terminal == nil {
                terminal = try await ssh.openTerminal(cols: size.cols, rows: size.rows, command: host.startCommand, observer: observer)
                isMosh = false
            }
            phase = .live
        } catch DonutError.HostKeyUnpinned(let fp) {
            phase = .confirmPin(fp)
        } catch DonutError.HostKeyMismatch(let expected, let got) {
            phase = .pinMismatch(expected: expected, got: got)
        } catch {
            phase = .failed(Self.describe(error))
        }
    }

    func trust(_ fingerprint: String) async {
        host.pin = fingerprint
        onPin(fingerprint)
        phase = .idle
        await connect()
    }

    func disconnect() async {
        terminal?.end()
        await ssh?.disconnect()
        terminal = nil; ssh = nil; staleSeconds = nil
    }

    /// Network path changed or app came back to the foreground.
    func networkChanged() {
        if isMosh { terminal?.roam() } else if case .live = phase, ssh?.isClosed() == true {
            phase = .ended("connection lost")
        }
    }

    func resize(cols: UInt16, rows: UInt16) {
        guard cols > 0, rows > 0, (cols, rows) != size else { return }
        size = (cols, rows)
        try? terminal?.resize(cols: cols, rows: rows)
    }

    // MARK: input

    func key(_ k: TermKey) {
        try? terminal?.sendKey(key: k, mods: mods.consume())
    }

    func type(_ text: String) {
        let m = mods.consume()
        if (m.ctrl || m.alt), text.count == 1 {
            try? terminal?.sendKey(key: .char(c: text), mods: m)
        } else if text == "\n" {
            try? terminal?.sendKey(key: .enter, mods: m)
        } else {
            try? terminal?.sendText(text: text)
        }
    }

    func ctrlC() { try? terminal?.sendKey(key: .char(c: "c"), mods: KeyMods(ctrl: true, alt: false, shift: false)) }

    func paste(_ text: String) { try? terminal?.paste(text: text) }
    func insert(_ text: String) { try? terminal?.insert(text: text) }
    func scroll(_ lines: Int32) { terminal?.scroll(lines: lines); frame &+= 1 }

    // MARK: core callbacks (already on main)

    fileprivate func updated() { frame &+= 1 }
    fileprivate func titled(_ t: String) { title = t }
    fileprivate func connection(_ stale: UInt32?) { staleSeconds = stale }
    fileprivate func exited(_ code: UInt32?) {
        phase = .ended(code.map { "exited \($0)" } ?? "connection closed")
    }

    static func describe(_ e: Error) -> String {
        switch e {
        case DonutError.AuthRejected(let user):
            // A key donut had to replace is the likely reason: say so.
            "The host refused this phone's key for \(user). Add it to ~/.ssh/authorized_keys." + (DeviceKey.recoveryNotice.map { " \($0)" } ?? "")
        case DonutError.Network(let m): m
        case DonutError.Key(let m): m
        // Said as the terminal screen says it, not as the enum's debug text (the host screen and
        // Fleet showed "HostKeyMismatch(expected: …, got: …)").
        case DonutError.HostKeyMismatch(let expected, let got):
            "Host key changed: expected \(expected), got \(got). This can mean the host was reinstalled, or someone is in the middle. Not connecting."
        default: String(describing: e)
        }
    }
}

/// Core → main thread hop. Updates are coalesced: at most one pending redraw at a time.
private final class Observer: TerminalObserver, @unchecked Sendable {
    weak var owner: TerminalController?
    private let pending = NSLock()
    private var scheduled = false

    @MainActor init(_ owner: TerminalController) { self.owner = owner }

    func onUpdate() {
        pending.lock(); defer { pending.unlock() }
        guard !scheduled else { return }
        scheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.pending.lock(); self.scheduled = false; self.pending.unlock()
            MainActor.assumeIsolated { self.owner?.updated() }
        }
    }

    func onTitle(title: String) { DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.titled(title) } } }
    func onBell() { DispatchQueue.main.async { UINotificationFeedbackGenerator().notificationOccurred(.warning) } }
    func onConnection(staleSeconds: UInt32?) { DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.connection(staleSeconds) } } }
    func onExit(exitStatus: UInt32?) { DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.exited(exitStatus) } } }
}

/// Sticky Ctrl/Alt from the key bar: one tap arms for the next key, double tap locks.
@MainActor @Observable
final class StickyMods {
    enum State { case off, once, locked }
    var ctrl: State = .off
    var alt: State = .off

    func tapCtrl() { ctrl = Self.next(ctrl) }
    func tapAlt() { alt = Self.next(alt) }

    private static func next(_ s: State) -> State {
        switch s {
        case .off: .once
        case .once: .locked
        case .locked: .off
        }
    }

    func consume() -> KeyMods {
        let m = KeyMods(ctrl: ctrl != .off, alt: alt != .off, shift: false)
        if ctrl == .once { ctrl = .off }
        if alt == .once { alt = .off }
        return m
    }
}
