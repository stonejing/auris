#if DEBUG
import Foundation

/// For trying the app in the simulator from a script (`simctl launch` with
/// `SIMCTL_CHILD_`-prefixed variables): log in, open the first book, play.
///
/// - `AURIS_TEST_URL`, `AURIS_TEST_USER`, `AURIS_TEST_PASSWORD`: log in if not logged in yet
/// - `AURIS_TEST_OPEN=1`: open the first book on the shelf
/// - `AURIS_TEST_PLAY=1`: and start reading it
/// - `AURIS_TEST_SLEEP=<minutes>`: with the sleep timer set
enum DebugLaunch {
    static var env: [String: String] { ProcessInfo.processInfo.environment }
    static var open: Bool { env["AURIS_TEST_OPEN"] != nil || play }
    static var play: Bool { env["AURIS_TEST_PLAY"] != nil }

    @MainActor
    static func logIn(_ account: Account) async {
        guard account.client == nil, let user = env["AURIS_TEST_USER"], let password = env["AURIS_TEST_PASSWORD"] else { return }
        do {
            try await account.login(username: user, password: password, url: env["AURIS_TEST_URL"] ?? Account.defaultURL)
        } catch {
            print("DebugLaunch: login failed: \(error)")
        }
    }
}
#endif
