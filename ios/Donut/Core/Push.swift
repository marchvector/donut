import SwiftUI
import UserNotifications

/// APNs registration and notification taps. The token goes to each host's
/// `~/.config/donut/devices.json` (HubController registers it on connect); donut-notifier on
/// the host pushes when an agent becomes blocked.
final class PushDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    static let tokenKey = "donut.apnsToken"
    static let tapped = Notification.Name("donut.pushTapped")

    func application(_ app: UIApplication, didFinishLaunchingWithOptions _: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        #if DEBUG
        // UI tests: damage the stored device key before anything loads it.
        DeviceKey.applyTestHook(ProcessInfo.processInfo.environment["DONUT_TEST_KEYCHAIN"])
        if ProcessInfo.processInfo.environment["DONUT_NO_PUSH"] == "1" { return true } // UI tests: no permission prompt
        #endif
        Task {
            let ok = (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .badge, .sound])) ?? false
            if ok { await MainActor.run { app.registerForRemoteNotifications() } }
        }
        return true
    }

    func application(_: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
        UserDefaults.standard.set(token.map { String(format: "%02x", $0) }.joined(), forKey: Self.tokenKey)
    }

    func application(_: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        // Simulator / no push entitlement: the app works, it just won't be told about blocked agents.
    }

    static var token: String? { UserDefaults.standard.string(forKey: tokenKey) }

    static var environment: String {
        #if DEBUG
        "sandbox"
        #else
        "production"
        #endif
    }

    // Show banners while the app is open too: a blocked agent matters even then.
    func userNotificationCenter(_: UNUserNotificationCenter, willPresent _: UNNotification) async -> UNNotificationPresentationOptions {
        [.banner, .sound, .badge]
    }

    func userNotificationCenter(_: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        await MainActor.run { Self.route(info) }
    }

    /// `{"donut": {"route": <this app's id for the host>, "address": "t3"}}` → open that agent
    /// (each window checks it against its saved hosts with `pushTarget`).
    @MainActor static func route(_ info: [AnyHashable: Any]) {
        guard let d = info["donut"] as? [String: Any] else { return }
        NotificationCenter.default.post(name: tapped, object: nil, userInfo: ["donut": d])
    }
}
