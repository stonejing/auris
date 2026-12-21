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
    private static let userKey = "cloudUser"
    private static let keychainService = "com.forgotway.auris"
    private static let keychainAccount = "token"
    /// Auris Cloud's API; only changed for trying another server.
    nonisolated static let defaultURL = "https://auris-api.stonejing.com"

    var savedURL: String { UserDefaults.standard.string(forKey: Self.urlKey) ?? Self.defaultURL }
    /// Who is logged in, as they typed it.
    var username: String { UserDefaults.standard.string(forKey: Self.userKey) ?? "" }

    init() {
        if let url = URL(string: savedURL), let token = Self.readToken() {
            client = CloudClient(base: url, token: token)
        }
    }

    func login(username: String, password: String, url: String = Account.defaultURL) async throws {
        var trimmed = url.trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        if trimmed.isEmpty { trimmed = Self.defaultURL }
        guard let base = URL(string: trimmed + "/"), base.scheme == "https" || base.scheme == "http" else {
            throw CloudError.server("服务器地址要以 https:// 开头")
        }
        let name = username.trimmingCharacters(in: .whitespaces)
        let reply = try await CloudClient.login(base: base, username: name, password: password, device: Self.deviceName)
        Self.writeToken(reply.token)
        UserDefaults.standard.set(base.absoluteString, forKey: Self.urlKey)
        UserDefaults.standard.set(name, forKey: Self.userKey)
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
