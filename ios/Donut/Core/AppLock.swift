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
    @ObservationIgnored private var window: UIWindow?
    private(set) var unavailable: String?
    private var backgroundedAt: Date?
    @ObservationIgnored @AppStorage("donut.lockEnabled") private var stored = true
    /// Debug automation bypass for this launch only (never persisted).
    @ObservationIgnored var bypass = false
    var enabled: Bool {
        get { stored && !bypass }
        set { stored = newValue }
    }

    /// At launch: show the lock window (it asks for Face ID itself), or open straight away.
    func start() {
        if enabled { syncWindow() } else { locked = false }
    }

    func unlock() async {
        guard enabled else { locked = false; return }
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

    private func syncWindow() {
        let show = enabled && (locked || obscured)
        if show {
            if window == nil {
                guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first else { return }
                let w = UIWindow(windowScene: scene)
                w.windowLevel = .alert + 1
                w.rootViewController = UIHostingController(rootView: LockOverlay(lock: self).preferredColorScheme(.dark))
                window = w
            }
            window?.isHidden = false
            window?.makeKeyAndVisible()
        } else {
            window?.isHidden = true
            window = nil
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
                    Button("Unlock") { Task { await lock.unlock() } }.buttonStyle(.borderedProminent)
                }
                .task { await lock.unlock() }
            }
        }
    }
}
