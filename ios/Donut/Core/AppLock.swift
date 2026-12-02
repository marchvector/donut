import LocalAuthentication
import SwiftUI

/// Face ID / passcode lock: at launch and after 60 s in the background. The app holds keys with
/// full shell access to your machines, so it locks like a password manager.
@MainActor @Observable
final class AppLock {
    private(set) var locked = true
    private(set) var unavailable: String?
    private var backgroundedAt: Date?
    @ObservationIgnored @AppStorage("donut.lockEnabled") var enabled = true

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
        case .background: backgroundedAt = Date()
        case .active:
            if let t = backgroundedAt, Date().timeIntervalSince(t) > 60, enabled { locked = true }
            backgroundedAt = nil
        default: break
        }
    }
}

struct LockOverlay: View {
    let lock: AppLock
    var body: some View {
        ZStack {
            Rectangle().fill(.black).ignoresSafeArea()
            VStack(spacing: 16) {
                Image(systemName: "lock.fill").font(.system(size: 44)).foregroundStyle(Theme.accent)
                Text("donut is locked").font(.headline)
                Button("Unlock") { Task { await lock.unlock() } }.buttonStyle(.borderedProminent)
            }
        }
        .task { await lock.unlock() }
    }
}
