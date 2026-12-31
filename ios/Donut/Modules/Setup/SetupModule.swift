import SwiftUI

/// Host setup (#71 placeholder): what this host is missing for the modules that are on, and the
/// setup actions that would add it (`ModuleStatus.setupAction`: install-hc, gh-login,
/// unlock-keychain, …). Running them is the Setup slice; it replaces this file.
struct SetupModule: View {
    let ctx: ModuleContext
    /// The action a Set up button asked for, if any.
    var action: String?

    var body: some View {
        let missing = ctx.modules.statuses.filter { $0.state == .unavailable }
        ModulePlaceholder(ctx: ctx, detail: "Setting a host up from the phone arrives in a later slice.") {
            if let action {
                Text("Action: \(action)").font(Theme.monoSmall).accessibilityIdentifier("module.setup.action")
            }
            ForEach(missing) { s in
                VStack(alignment: .leading, spacing: 2) {
                    Text(s.title).font(.subheadline)
                    if let h = s.hint { Text(h).font(.caption).foregroundStyle(Theme.dim) }
                    if let a = s.setupAction { Text(a).font(Theme.monoSmall).foregroundStyle(Theme.dim) }
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("module.setup.missing.\(s.id)")
            }
        }
    }
}
