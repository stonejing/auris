import Foundation

// The shapes of Auris Cloud's API, which are the desktop app's: see crates/cloud/src/books.rs.
// Keys arrive in snake_case and are decoded with `.convertFromSnakeCase`.

struct Book: Codable, Identifiable, Hashable {
    /// `cloud/<id>`: also the book's path in the API.
    let key: String
    let title: String
    let authors: [String]
    let hasCover: Bool
    let progress: Progress?

    var id: String { key }
}

struct Progress: Codable, Hashable {
    let seq: Int
    let chapter: Int
    let total: Int
    let updatedAt: String?

    var fraction: Double { total > 0 ? Double(seq + 1) / Double(total) : 0 }
}

struct BookDetail: Codable {
    let key: String
    let title: String
    let authors: [String]
    let hasCover: Bool
    let progress: Progress?
    /// The book's own speaking rate; nil follows the settings.
    let rate: Double?
}

struct ChapterInfo: Codable, Hashable, Identifiable {
    let idx: Int
    let title: String
    let firstSeq: Int
    let count: Int
    let level: Int

    var id: Int { idx }
    func contains(_ seq: Int) -> Bool { seq >= firstSeq && seq < firstSeq + count }
}

struct Outline: Codable {
    let chapters: [ChapterInfo]
    let total: Int

    func chapter(of seq: Int) -> ChapterInfo? {
        chapters.first { $0.contains(seq) }
    }
}

struct ChapterText: Codable {
    let idx: Int
    let paras: [Para]

    /// The sentences in reading order.
    var sentences: [Sentence] { paras.flatMap(\.sentences) }
}

struct Para: Codable, Hashable {
    /// "heading", "para" or "image" (whose one sentence is a path inside the book).
    let kind: String
    let sentences: [Sentence]
}

struct Sentence: Codable, Hashable, Identifiable {
    let seq: Int
    let text: String
    /// Something to say; false for a picture.
    let speak: Bool
    let lang: String

    var id: Int { seq }
}

struct Clip: Codable {
    let seq: Int
    /// `/api/audio/<key>.mp3`.
    let url: String
    let voice: String
}

struct LoginReply: Codable {
    let token: String
    let deviceId: String
}

struct SettingsReply: Codable {
    let settings: Settings
}

struct Settings: Codable {
    let rate: Double
}
