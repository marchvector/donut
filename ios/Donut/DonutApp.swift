import SwiftUI

@main
struct DonutApp: App {
    @State private var hosts = HostStore()

    var body: some Scene {
        WindowGroup {
            HostsScreen()
                .environment(hosts)
                .preferredColorScheme(.dark)
                .tint(Theme.accent)
        }
    }
}

enum Theme {
    static let accent = Color(red: 0.95, green: 0.55, blue: 0.75)
    static let dim = Color.secondary
    static let danger = Color.red
    static let mono = Font.system(.body, design: .monospaced)
    static let monoSmall = Font.system(.caption, design: .monospaced)
}
