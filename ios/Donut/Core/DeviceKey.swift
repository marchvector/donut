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
    /// Set when the stored key was unreadable or missing and this new one replaced it: hosts that
    /// trusted the old key refuse this one until it's added to their authorized_keys.
    let recovered: String?

    private init(_ backing: Backing, comment: String, recovered: String? = nil) {
        self.backing = backing
        self.comment = comment
        self.recovered = recovered
    }

    /// Ephemeral software key (tests).
    static func ephemeral(comment: String = "donut-test") -> DeviceKey {
        DeviceKey(.software(P256.Signing.PrivateKey()), comment: comment)
    }

    static let unreadableNotice = "This phone's SSH key couldn't be read from the Keychain, so donut made a new one. "
        + "Hosts that trusted the old key will refuse it until you add the new key to ~/.ssh/authorized_keys."
    static let missingNotice = "This phone's SSH key was missing from the Keychain, so donut made a new one. "
        + "Hosts that trusted the old key will refuse it until you add the new key to ~/.ssh/authorized_keys."

    private static let lock = NSLock()
    nonisolated(unsafe) private static var lastRecovery: String?
    /// The last replacement this launch (the `recovered` of the key that replaced it), for
    /// messages such as an "authorized_keys refused this key" error.
    static var recoveryNotice: String? { lock.lock(); defer { lock.unlock() }; return lastRecovery }

    #if DEBUG
    /// Tests: forget the last replacement, so each case checks the notice its own load left.
    static func forgetRecoveryNotice() { lock.lock(); defer { lock.unlock() }; lastRecovery = nil }
    #endif

    /// Load the stored key for `tag`, or create one. A stored key that can't be read (corrupted,
    /// or an enclave key this device can't use) is replaced, and so is one that went missing
    /// after a key was made (`defaults` remembers that one was); the new key says so in
    /// `recovered`. Serialised, so concurrent first connects can't each make a different key.
    static func loadOrCreate(tag: String = "dev.donut.device-key", comment: String = "donut",
                             defaults: UserDefaults = .standard) throws -> DeviceKey {
        lock.lock(); defer { lock.unlock() }
        let made = "\(tag).made"
        let recovered: String?
        if let blob = try Keychain.read(tag) {
            if SecureEnclave.isAvailable, let k = try? SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: blob) {
                defaults.set(true, forKey: made)
                return DeviceKey(.enclave(k), comment: comment)
            }
            if let k = try? P256.Signing.PrivateKey(rawRepresentation: blob) {
                defaults.set(true, forKey: made)
                return DeviceKey(.software(k), comment: comment)
            }
            recovered = unreadableNotice
        } else {
            recovered = defaults.bool(forKey: made) ? missingNotice : nil
        }
        let key = try create(tag: tag, comment: comment, recovered: recovered)
        defaults.set(true, forKey: made)
        if let recovered { lastRecovery = recovered }
        return key
    }

    private static func create(tag: String, comment: String, recovered: String?) throws -> DeviceKey {
        if SecureEnclave.isAvailable {
            let k = try SecureEnclave.P256.Signing.PrivateKey()
            try Keychain.write(tag, k.dataRepresentation)
            return DeviceKey(.enclave(k), comment: comment, recovered: recovered)
        }
        let k = P256.Signing.PrivateKey()
        try Keychain.write(tag, k.rawRepresentation)
        return DeviceKey(.software(k), comment: comment, recovered: recovered)
    }

    #if DEBUG
    /// UI tests (`DONUT_TEST_KEYCHAIN`): `corrupt` overwrites the stored key with junk; `missing`
    /// deletes it after recording that a key had been made.
    static func applyTestHook(_ what: String?, tag: String = "dev.donut.device-key") {
        switch what {
        case "corrupt": try? Keychain.write(tag, Data("not a key".utf8))
        case "missing": UserDefaults.standard.set(true, forKey: "\(tag).made"); Keychain.delete(tag)
        default: break
        }
    }
    #endif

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
            throw DonutError.Key(detail: "sign failed: \(error)")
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

    /// The item's bytes, or nil when there is no such item. Any other failure (the Keychain
    /// still locked before first unlock, say) throws: it must never look like a missing key, or
    /// the caller would replace a good one.
    static func read(_ tag: String) throws -> Data? {
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: tag,
            kSecReturnData as String: true,
        ]
        var out: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &out)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw DonutError.Key(detail: "Keychain error \(status) reading this phone's key") }
        return (out as? Data) ?? Data()
    }

    static func delete(_ tag: String) {
        SecItemDelete([kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: tag] as CFDictionary)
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
            throw DonutError.Key(detail: status == errSecMissingEntitlement
                ? "Keychain unavailable: this build isn't signed with keychain access (error -34018)"
                : "Keychain error \(status)")
        }
    }
}
