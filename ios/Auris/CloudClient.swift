import Foundation

enum CloudError: LocalizedError {
    /// The token was refused: logged out from another device, say.
    case unauthorized
    case server(String)

    var errorDescription: String? {
        switch self {
        case .unauthorized: return "请重新登录"
        case .server(let message): return message
        }
    }
}

/// Auris Cloud's API, as this device (`Authorization: Bearer <token>`).
final class CloudClient: @unchecked Sendable {
    let base: URL
    let token: String
    private let session: URLSession

    init(base: URL, token: String) {
        self.base = base
        self.token = token
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 60
        session = URLSession(configuration: config)
    }

    static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()

    /// Logs a device in; the token it gets is what every other request carries.
    static func login(base: URL, username: String, password: String, device: String) async throws -> LoginReply {
        var req = URLRequest(url: base.appendingPathComponent("api/auth/login"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONEncoder().encode(["username": username, "password": password, "device": device])
        let (data, res) = try await URLSession.shared.data(for: req)
        try check(data, res)
        return try decoder.decode(LoginReply.self, from: data)
    }

    private static func check(_ data: Data, _ res: URLResponse) throws {
        guard let http = res as? HTTPURLResponse else { return }
        if (200..<300).contains(http.statusCode) { return }
        let message = (try? JSONDecoder().decode([String: String].self, from: data))?["error"]
        if http.statusCode == 401, message == nil || message == "请先登录" { throw CloudError.unauthorized }
        throw CloudError.server(message ?? "Auris Cloud 返回 \(http.statusCode)")
    }

    /// `path` is relative to the site, like the API's own URLs (`/api/audio/…`).
    func url(_ path: String) -> URL {
        URL(string: path.hasPrefix("/") ? String(path.dropFirst()) : path, relativeTo: base)!.absoluteURL
    }

    private func request(_ path: String, method: String = "GET", body: Data? = nil) -> URLRequest {
        var req = URLRequest(url: url(path))
        req.httpMethod = method
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.httpBody = body
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return req
    }

    func data(_ path: String) async throws -> Data {
        let (data, res) = try await session.data(for: request(path))
        try Self.check(data, res)
        return data
    }

    func get<T: Decodable>(_ path: String, as: T.Type = T.self) async throws -> T {
        try Self.decoder.decode(T.self, from: try await data(path))
    }

    func send(_ path: String, method: String = "PUT", json: [String: Any]) async throws {
        let body = try JSONSerialization.data(withJSONObject: json)
        let (data, res) = try await session.data(for: request(path, method: method, body: body))
        try Self.check(data, res)
    }

    // MARK: The calls the app makes

    func books() async throws -> [Book] { try await get("/api/books") }
    func book(_ key: String) async throws -> BookDetail { try await get("/api/books/\(key)") }
    func outline(_ key: String) async throws -> Outline { try await get("/api/books/\(key)/outline") }
    func chapter(_ key: String, _ idx: Int) async throws -> ChapterText { try await get("/api/books/\(key)/chapters/\(idx)") }
    func clip(_ key: String, _ seq: Int) async throws -> Clip { try await get("/api/books/\(key)/tts/\(seq)") }
    func cover(_ key: String) async throws -> Data { try await data("/api/books/\(key)/cover") }
    func settings() async throws -> Settings { try await get("/api/settings", as: SettingsReply.self).settings }

    func saveProgress(_ key: String, seq: Int) async throws {
        try await send("/api/books/\(key)/progress", json: ["seq": seq])
    }

    func saveRate(_ key: String, rate: Double?) async throws {
        let value: Any = rate ?? NSNull()
        try await send("/api/books/\(key)/rate", json: ["rate": value])
    }

    func logout() async throws {
        try await send("/api/auth/logout", method: "POST", json: [:])
    }
}
