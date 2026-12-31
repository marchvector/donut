import Observation
import SwiftUI

/// The folder the Files and Changes modules follow on one host (#75), as herdr-app's Files and
/// Changes mods follow the focused pane: the focused terminal's working folder, else the first
/// space's. Focus is phone-local: whatever module focuses a pane (Spaces, Tabs, Panes) sets
/// `focused` to its terminal's address. The person can also pick another folder; that holds
/// until focus moves.
@MainActor @Observable
final class WorkingFolder {
    private static var byHost: [UUID: WorkingFolder] = [:]
    /// The one per host, shared by every module of the host.
    static func of(_ host: UUID) -> WorkingFolder {
        if let w = byHost[host] { return w }
        let w = WorkingFolder()
        byHost[host] = w
        return w
    }

    /// The focused terminal's address (phone-local), if any.
    var focused: String? {
        didSet { if focused != oldValue { picked = nil } }
    }
    /// A folder the person chose from the list.
    var picked: String?
    /// Every folder on offer: the herdr-app spaces' and the terminals' (core `workingFolders`).
    private(set) var folders: [WorkFolder] = []

    /// The folder to show, or nil before anything is known (then a module shows the home folder).
    var current: String? { picked ?? focusFolder(folders: folders, focused: focused) }

    /// What the current folder is called (its space or terminal), else its last component.
    var label: String? {
        guard let c = current else { return nil }
        return folders.first { $0.path == c }?.label ?? (c as NSString).lastPathComponent
    }

    /// Ask the hub again (cheap: one doc read and the table it already has).
    func refresh(_ hub: HubController) async {
        guard let h = hub.hub else { return }
        folders = await h.workingFolders()
    }
}

/// The folder menu at the top of Files and Changes: what's shown, and every other folder on offer.
struct WorkingFolderPicker: View {
    let working: WorkingFolder
    /// Shown when nothing is known yet (the SFTP home).
    var fallback: String?
    let id: String

    var body: some View {
        Menu {
            ForEach(working.folders, id: \.path) { f in
                Button {
                    working.picked = f.path
                } label: {
                    Label("\(f.label) · \(FolderScreen.shown((f.path as NSString).lastPathComponent))",
                          systemImage: f.path == working.current ? "checkmark" : "folder")
                }
                .accessibilityIdentifier("\(id).folder.\(f.path)")
            }
            if working.folders.isEmpty { Text("No other folders: start an agent or open a space") }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "folder")
                Text(FolderScreen.shown(working.label ?? fallback.map { ($0 as NSString).lastPathComponent } ?? "Home"))
                    .lineLimit(1)
                Image(systemName: "chevron.up.chevron.down").font(.caption2)
            }
            .font(.subheadline.weight(.medium))
        }
        .accessibilityIdentifier("\(id).folder")
        .accessibilityValue(working.current ?? fallback ?? "")
    }
}

/// A git mark beside a name: herdr-app's letters and colours (A new, D deleted, U conflict, M changed).
struct GitMark: View {
    let mark: String

    var body: some View {
        Text(mark)
            .font(.caption.monospaced().bold())
            .foregroundStyle(Self.color(mark))
            .accessibilityLabel(Self.spoken(mark))
    }

    static func color(_ m: String) -> Color {
        switch m {
        case "A": .green
        case "D", "U": .red
        default: .orange
        }
    }

    static func spoken(_ m: String) -> String {
        switch m {
        case "A": "new"
        case "D": "deleted"
        case "U": "conflict"
        default: "changed"
        }
    }
}

extension ChangeKind {
    var letter: String {
        switch self {
        case .modified: "M"
        case .added: "A"
        case .deleted: "D"
        case .conflicted: "U"
        }
    }
}
