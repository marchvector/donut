import LocalAuthentication
import UIKit
import SwiftUI

/// Face ID / passcode lock: at launch and after 60 s in the background. The app holds keys with
/// full shell access to your machines, so it locks like a password manager.
@MainActor @Observable
final class AppLock {
    private(set) var locked = true { didSet { syncWindow() } }
    /// Covers the UI while backgrounded (app switcher snapshot) even when not locked.
    var obscured = false { didSet { syncWindow() } }
    /// The lock lives in its own window above everything, so sheets (compose, peek, editor,
    /// the key sheet) can't sit on top of it.
    /// One per connected scene: every iPad window is covered, not just the first.
    @ObservationIgnored private var windows: [ObjectIdentifier: UIWindow] = [:]
    @ObservationIgnored private var unlocking = false
    private(set) var unavailable: String?
    private var backgroundedAt: Date?
    @ObservationIgnored @AppStorage("donut.lockEnabled") private var stored = true
    /// Debug automation bypass for this launch only (never persisted).
    @ObservationIgnored var bypass = false
    /// Debug UI tests (`DONUT_TEST_LOCK=1`): locked at launch whatever the setting, and opened only
    /// by tapping Unlock (no Face ID or passcode, which a simulator test can't give).
    @ObservationIgnored private(set) var testLock = false
    var enabled: Bool {
        get { (stored || testLock) && !bypass }
        set { stored = newValue }
    }

    init() {
        #if DEBUG
        testLock = ProcessInfo.processInfo.environment["DONUT_TEST_LOCK"] == "1"
        #endif
    }

    /// At launch: show the lock window (it asks for Face ID itself), or open straight away.
    func start() {
        if enabled { syncWindow() } else { locked = false }
    }

    func unlock(tapped: Bool = false) async {
        guard enabled else { locked = false; return }
        if testLock {
            if tapped { locked = false }
            return
        }
        // Each window's cover asks on appear; one Face ID prompt is enough.
        guard !unlocking else { return }
        unlocking = true
        defer { unlocking = false }
        let ctx = LAContext()
        var err: NSError?
        guard ctx.canEvaluatePolicy(.deviceOwnerAuthentication, error: &err) else {
            // No passcode set on the device: there is nothing to unlock with.
            unavailable = "Set a device passcode to protect donut."
            locked = false
            return
        }
        do {
            locked = !(try await ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: "Unlock donut"))
        } catch {
            locked = true
        }
    }

    func phaseChanged(_ p: ScenePhase) {
        switch p {
        case .background:
            backgroundedAt = Date()
            obscured = enabled
        case .inactive:
            obscured = enabled
            // Coming back from the background: relock *before* the scene delivers any link or
            // notification tap that woke us (those arrive ahead of .active).
            if let t = backgroundedAt, Date().timeIntervalSince(t) > 60, enabled { locked = true }
        case .active:
            if let t = backgroundedAt, Date().timeIntervalSince(t) > 60, enabled { locked = true }
            backgroundedAt = nil
            obscured = false
        @unknown default: break
        }
    }

    /// A window opened (iPad multi-window): cover it too if the app is locked.
    func sceneConnected() { syncWindow() }

    private func syncWindow() {
        let show = enabled && (locked || obscured)
        guard show else {
            windows.values.forEach { $0.isHidden = true }
            windows = [:]
            return
        }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let live = Set(scenes.map(ObjectIdentifier.init))
        for (k, w) in windows where !live.contains(k) {
            w.isHidden = true
            windows[k] = nil
        }
        for scene in scenes {
            let key = ObjectIdentifier(scene)
            let w = windows[key] ?? {
                let w = UIWindow(windowScene: scene)
                w.windowLevel = .alert + 1
                w.rootViewController = UIHostingController(rootView: LockOverlay(lock: self).preferredColorScheme(.dark))
                return w
            }()
            windows[key] = w
            w.isHidden = false
            w.makeKeyAndVisible()
        }
    }
}

struct LockOverlay: View {
    let lock: AppLock
    var body: some View {
        ZStack {
            Rectangle().fill(.black).ignoresSafeArea()
            if lock.locked {
                VStack(spacing: 16) {
                    Image(systemName: "lock.fill").font(.system(size: 44)).foregroundStyle(Theme.accent)
                    Text("donut is locked").font(.headline)
                    Button("Unlock") { Task { await lock.unlock(tapped: true) } }.buttonStyle(.borderedProminent)
                }
                .task { await lock.unlock() }
            }
        }
    }
}
