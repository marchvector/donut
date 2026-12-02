import SwiftUI

@main
struct DonutApp: App {
    var body: some Scene {
        WindowGroup { ContentView() }
    }
}

struct ContentView: View {
    var body: some View {
        VStack(spacing: 12) {
            Text("donut").font(.largeTitle.bold())
            Text(coreVersion()).font(.caption.monospaced()).foregroundStyle(.secondary)
        }
    }
}
