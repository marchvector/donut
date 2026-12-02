import CryptoKit
import Foundation
import Security

/// The device SSH key: Secure Enclave P-256 when available (device), software P-256 otherwise
/// (Simulator, macOS smoke tests). Persisted in the Keychain; the SE key's blob is only a handle.
final class DeviceKey: DeviceSigner, @unchecked Sendable {
    private enum Backing {
        case enclave(SecureEnclave.P256.Signing.PrivateKey)
        case software(P256.Signing.PrivateKey)
    }

    private let backing: Backing
    let comment: String

    private init(_ backing: Backing, comment: String) {
        self.backing = backing
        self.comment = comment
    }

    /// Ephemeral software key (tests).
    static func ephemeral(comment: String = "donut-test") -> DeviceKey {
        DeviceKey(.software(P256.Signing.PrivateKey()), comment: comment)
    }

    /// Load the stored key for `tag`, or create one.
    static func loadOrCreate(tag: String = "dev.donut.device-key", comment: String = "donut") throws -> DeviceKey {
        if let blob = Keychain.read(tag) {
            if SecureEnclave.isAvailable, let k = try? SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: blob) {
                return DeviceKey(.enclave(k), comment: comment)
            }
            return DeviceKey(.software(try P256.Signing.PrivateKey(rawRepresentation: blob)), comment: comment)
        }
        if SecureEnclave.isAvailable {
            let k = try SecureEnclave.P256.Signing.PrivateKey()
            try Keychain.write(tag, k.dataRepresentation)
            return DeviceKey(.enclave(k), comment: comment)
        }
        let k = P256.Signing.PrivateKey()
        try Keychain.write(tag, k.rawRepresentation)
        return DeviceKey(.software(k), comment: comment)
    }

    var isHardwareBacked: Bool {
        if case .enclave = backing { return true }
        return false
    }

    private var publicKey: P256.Signing.PublicKey {
        switch backing {
        case .enclave(let k): k.publicKey
        case .software(let k): k.publicKey
        }
    }

    // MARK: DeviceSigner

    func publicKeyOpenssh() -> String {
        var blob = Data()
        blob.appendSSHString(Data("ecdsa-sha2-nistp256".utf8))
        blob.appendSSHString(Data("nistp256".utf8))
        blob.appendSSHString(publicKey.x963Representation)
        return "ecdsa-sha2-nistp256 \(blob.base64EncodedString()) \(comment)"
    }

    func signDer(data: Data) throws -> Data {
        do {
            switch backing {
            case .enclave(let k): return try k.signature(for: data).derRepresentation
            case .software(let k): return try k.signature(for: data).derRepresentation
            }
        } catch {
            throw DonutError.Key(message: "sign failed: \(error)")
        }
    }
}

extension Data {
    mutating func appendSSHString(_ d: Data) {
        var len = UInt32(d.count).bigEndian
        append(Data(bytes: &len, count: 4))
        append(d)
    }
}

enum Keychain {
    /// Shared with the File Provider extension on device (Info.plist DonutKeychainGroup).
    /// Simulator/ad-hoc builds lack the entitlement, so writes fall back to the default group.
    static var sharedGroup: String? {
        guard let g = Bundle.main.object(forInfoDictionaryKey: "DonutKeychainGroup") as? String,
              !g.hasPrefix("$("), !g.hasPrefix(".") else { return nil }
        return g
    }

    static func read(_ tag: String) -> Data? {
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: tag,
            kSecReturnData as String: true,
        ]
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess else { return nil }
        return out as? Data
    }

    static func write(_ tag: String, _ data: Data) throws {
        var q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: tag,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecValueData as String: data,
        ]
        if let group = sharedGroup { q[kSecAttrAccessGroup as String] = group }
        SecItemDelete(q as CFDictionary)
        var status = SecItemAdd(q as CFDictionary, nil)
        if status == errSecMissingEntitlement, q[kSecAttrAccessGroup as String] != nil {
            q.removeValue(forKey: kSecAttrAccessGroup as String)
            SecItemDelete(q as CFDictionary)
            status = SecItemAdd(q as CFDictionary, nil)
        }
        guard status == errSecSuccess else {
            throw DonutError.Key(message: status == errSecMissingEntitlement
                ? "Keychain unavailable: this build isn't signed with keychain access (error -34018)"
                : "Keychain error \(status)")
        }
    }
}
