import Foundation
import Observation

/// One SFTP session per host screen visit; every folder view shares it.
@MainActor @Observable
final class FilesController {
    enum Phase: Equatable { case connecting, ready(home: String), failed(String) }
    private(set) var phase: Phase = .connecting
    private var ssh: SshSession?
    private(set) var files: RemoteFiles?
    let host: Host

    init(host: Host) { self.host = host }

    func start() async {
        guard files == nil else { return }
        phase = .connecting
        do {
            let ssh = try await SshSession.connect(target: host.target, signer: try DeviceKey.loadOrCreate())
            self.ssh = ssh
            let files = try await ssh.openFiles()
            self.files = files
            phase = .ready(home: try await files.home())
        } catch {
            phase = .failed(TerminalController.describe(error))
        }
    }

    /// git over the same connection (the Files and Changes modules, #75); nil until connected.
    func git() -> HostGit? {
        guard let ssh, !ssh.isClosed() else { return nil }
        if let g = hostGit { return g }
        let g = HostGit(ssh: ssh)
        hostGit = g
        return g
    }
    @ObservationIgnored private var hostGit: HostGit?

    func stop() async {
        await ssh?.disconnect()
        ssh = nil; files = nil; hostGit = nil
    }
}

extension FileEntry: Identifiable { public var id: String { path } }

extension FileEntry {
    var icon: String {
        if isDir { return "folder" }
        if isSymlink { return "link" }
        switch (name as NSString).pathExtension.lowercased() {
        case "md", "txt", "log": return "doc.text"
        case "png", "jpg", "jpeg", "gif", "heic", "webp": return "photo"
        case "json", "yml", "yaml", "toml", "plist", "xml": return "curlybraces"
        case "zip", "gz", "tgz", "tar": return "doc.zipper"
        default: return "doc"
        }
    }

    var detail: String {
        var parts: [String] = []
        if !isDir { parts.append(ByteCountFormatter.string(fromByteCount: Int64(size), countStyle: .file)) }
        if let m = modified {
            parts.append(Date(timeIntervalSince1970: TimeInterval(m)).formatted(.relative(presentation: .named)))
        }
        return parts.joined(separator: " · ")
    }
}
