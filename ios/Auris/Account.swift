import Foundation
import Observation
import Security
import UIKit

/// Who this device is to Auris Cloud: the server's address (in UserDefaults)
/// and the device token (in the Keychain).
@MainActor
@Observable
final class Account {
    private(set) var client: CloudClient?

    private static let urlKey = "cloudURL"
    private static let keychainService = "com.forgotway.auris"
    private static let keychainAccount = "token"
    static let defaultURL = "https://auris.forgotway.com"

    var savedURL: String { UserDefaults.standard.string(forKey: Self.urlKey) ?? Self.defaultURL }

    init() {
        if let url = URL(string: savedURL), let token = Self.readToken() {
            client = CloudClient(base: url, token: token)
        }
    }

    func login(url: String, password: String, device: String) async throws {
        let trimmed = url.trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard let base = URL(string: trimmed + "/"), base.scheme == "https" || base.scheme == "http" else {
            throw CloudError.server("地址要以 https:// 开头")
        }
        let reply = try await CloudClient.login(base: base, password: password, device: device)
        Self.writeToken(reply.token)
        UserDefaults.standard.set(base.absoluteString, forKey: Self.urlKey)
        client = CloudClient(base: base, token: reply.token)
    }

    /// Forgets the token (and tells the cloud, if it can be reached).
    func logout() async {
        if let client { try? await client.logout() }
        forget()
    }

    /// The cloud no longer accepts the token.
    func forget() {
        Self.deleteToken()
        client = nil
    }

    static var deviceName: String { UIDevice.current.name }

    // MARK: Keychain

    private static var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: keychainService, kSecAttrAccount as String: keychainAccount]
    }

    private static func readToken() -> String? {
        var q = query
        q[kSecReturnData as String] = true
        var out: AnyObject?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let data = out as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    private static func writeToken(_ token: String) {
        deleteToken()
        var q = query
        q[kSecValueData as String] = Data(token.utf8)
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
        SecItemAdd(q as CFDictionary, nil)
    }

    private static func deleteToken() {
        SecItemDelete(query as CFDictionary)
    }
}
