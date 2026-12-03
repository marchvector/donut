import SwiftUI
import UIKit

/// Finds the `UIWindowScene` a SwiftUI view lives in and calls `onDisconnect` once when that
/// scene goes away (the user closes the window, or the system discards a background scene).
/// The observer is held by the notification centre, not by this view, so it still fires when
/// SwiftUI tears the view down before UIKit posts the notification.
struct SceneLifetime: UIViewRepresentable {
    let onDisconnect: @MainActor () -> Void

    func makeUIView(context: Context) -> Probe { Probe(onDisconnect: onDisconnect) }
    func updateUIView(_ view: Probe, context: Context) {}

    final class Probe: UIView {
        private let onDisconnect: @MainActor () -> Void
        private weak var scene: UIWindowScene?

        init(onDisconnect: @escaping @MainActor () -> Void) {
            self.onDisconnect = onDisconnect
            super.init(frame: .zero)
            isHidden = true
            isUserInteractionEnabled = false
        }

        required init?(coder: NSCoder) { nil }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            guard let s = window?.windowScene, s !== scene else { return }
            scene = s
            SceneLifetime.watch(s, onDisconnect)
        }
    }

    /// One registration per scene: a second probe in the same scene (or a re-attached view)
    /// does not add a second teardown.
    @MainActor private static var watched: [ObjectIdentifier: NSObjectProtocol] = [:]

    @MainActor private static func watch(_ scene: UIWindowScene, _ onDisconnect: @escaping @MainActor () -> Void) {
        let key = ObjectIdentifier(scene)
        guard watched[key] == nil else { return }
        watched[key] = NotificationCenter.default.addObserver(
            forName: UIScene.didDisconnectNotification, object: scene, queue: .main
        ) { _ in
            MainActor.assumeIsolated {
                if let token = watched.removeValue(forKey: key) { NotificationCenter.default.removeObserver(token) }
                onDisconnect()
            }
        }
    }
}
