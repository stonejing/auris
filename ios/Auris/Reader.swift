import AVFoundation
import Foundation
import MediaPlayer
import Observation
import UIKit

/// Reads a book aloud, sentence by sentence. A few sentences are kept queued in
/// an AVQueuePlayer, so playing on with the screen locked needs nothing from the
/// app between sentences; the queue is topped up as each one starts. Clips are
/// downloaded once and kept in Caches.
@MainActor
@Observable
final class Reader {
    private(set) var book: BookDetail?
    private(set) var outline: Outline?
    /// The sentence being read (or where reading will start).
    private(set) var seq = 0
    private(set) var playing = false
    private(set) var loading = false
    var error: String?
    private(set) var rate = 1.0
    private(set) var chapters: [Int: ChapterText] = [:]
    private(set) var cover: UIImage?

    /// The sleep timer, if one is set.
    private(set) var sleep: SleepTimer?
    /// When a timed sleep timer stops reading.
    private(set) var sleepEnds: Date?
    private var sleepTask: Task<Void, Never>?

    private var client: CloudClient?
    private let player = AVQueuePlayer()
    /// The sentence each queued item reads.
    private var itemSeq: [ObjectIdentifier: Int] = [:]
    /// Sentences queued, in order, starting with the one playing.
    private var queued: [Int] = []
    private var filling = false
    /// Bumped on every jump, so a fill started before it does not queue stale sentences.
    private var generation = 0
    private var savedSeq: Int?
    private var savedAt = Date.distantPast
    private var observation: NSKeyValueObservation?

    /// Sentences kept queued ahead of the one playing: about a minute of reading,
    /// to ride out the voice service failing for a while.
    private static let lookahead = 8
    /// Tries for one sentence before giving up: a few minutes, with the cloud's own retries.
    private static let fillTries = 12
    private static let fillRetryWait: Duration = .seconds(5)
    private static let saveEvery: TimeInterval = 10

    var chapter: ChapterInfo? { outline?.chapter(of: seq) }

    init() {
        player.actionAtItemEnd = .advance
        observation = player.observe(\.currentItem, options: [.new]) { [weak self] _, _ in
            Task { @MainActor in self?.currentItemChanged() }
        }
        setUpRemoteCommands()
        let center = NotificationCenter.default
        center.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
            let info = note.userInfo
            Task { @MainActor in self?.interrupted(info) }
        }
        center.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak self] note in
            let reason = (note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt).flatMap(AVAudioSession.RouteChangeReason.init)
            // Headphones pulled out: stop rather than read to the room.
            if reason == .oldDeviceUnavailable { Task { @MainActor in self?.pause() } }
        }
    }

    // MARK: Opening a book

    /// Opens a book where it was left. The work is not tied to the calling view:
    /// leaving the page (which cancels a view's task) does not undo it.
    func open(_ key: String, client: CloudClient) async {
        if book?.key == key { return }
        if let opening, openingKey == key {
            await opening.value
            return
        }
        openingKey = key
        let task = Task { await load(key, client: client) }
        opening = task
        await task.value
        if openingKey == key {
            opening = nil
            openingKey = nil
        }
    }

    private var opening: Task<Void, Never>?
    private var openingKey: String?

    private func load(_ key: String, client: CloudClient) async {
        stop()
        self.client = client
        book = nil
        outline = nil
        chapters = [:]
        cover = nil
        error = nil
        loading = true
        defer { loading = false }
        do {
            async let detail = client.book(key)
            async let outline = client.outline(key)
            async let settings = client.settings()
            let (d, o) = try await (detail, outline)
            book = d
            self.outline = o
            let defaults = try? await settings
            rate = d.rate ?? defaults?.rate ?? 1.0
            player.defaultRate = Float(rate)
            seq = d.progress?.seq ?? o.chapters.first?.firstSeq ?? 0
            savedSeq = d.progress?.seq
            if let idx = o.chapter(of: seq)?.idx { _ = await chapterText(idx) }
            if d.hasCover, let data = try? await client.cover(key) { cover = UIImage(data: data) }
            updateNowPlaying()
        } catch {
            report(error)
        }
    }

    /// Shows an error, except a cancelled request, which is no failure.
    private func report(_ error: Error) {
        if error is CancellationError || (error as? URLError)?.code == .cancelled { return }
        self.error = error.localizedDescription
    }

    /// A chapter's text, fetched once.
    func chapterText(_ idx: Int) async -> ChapterText? {
        if let c = chapters[idx] { return c }
        guard let client, let key = book?.key else { return nil }
        do {
            let c = try await client.chapter(key, idx)
            chapters[idx] = c
            return c
        } catch {
            report(error)
            return nil
        }
    }

    // MARK: Controls

    func play() {
        guard book != nil else { return }
        error = nil
        activateSession()
        playing = true
        if player.items().isEmpty {
            start(at: seq)
        } else {
            player.play()
        }
        updateNowPlaying()
    }

    func pause() {
        playing = false
        player.pause()
        saveProgress(force: true)
        updateNowPlaying()
    }

    func toggle() { playing ? pause() : play() }

    /// Moves to a sentence, reading on from there if reading now (or if `play`).
    func jump(to target: Int, play: Bool? = nil) {
        let resume = play ?? playing
        seq = target
        player.removeAllItems()
        itemSeq = [:]
        queued = []
        generation += 1
        saveProgress(force: true)
        if resume { self.play() } else { updateNowPlaying() }
        if let idx = outline?.chapter(of: target)?.idx { Task { _ = await chapterText(idx) } }
    }

    func next() {
        Task {
            if let n = await speakable(after: seq) { jump(to: n) }
        }
    }

    func previous() {
        Task {
            if let p = await speakable(before: seq) { jump(to: p) }
        }
    }

    func jumpChapter(_ delta: Int) {
        guard let outline, let current = chapter, let i = outline.chapters.firstIndex(of: current) else { return }
        let j = i + delta
        guard outline.chapters.indices.contains(j) else { return }
        jump(to: outline.chapters[j].firstSeq)
    }

    func setRate(_ r: Double) {
        rate = r
        player.defaultRate = Float(r)
        if playing { player.rate = Float(r) }
        updateNowPlaying()
        if let client, let key = book?.key { Task { try? await client.saveRate(key, rate: r) } }
    }

    // MARK: Sleep timer

    /// Sets (or with nil, cancels) the sleep timer. A timed one fades the
    /// voice out over its last seconds instead of cutting it off mid-word.
    func setSleep(_ timer: SleepTimer?) {
        sleepTask?.cancel()
        sleepTask = nil
        sleep = timer
        sleepEnds = nil
        player.volume = 1
        guard case .minutes(let m) = timer else { return }
        let end = Date().addingTimeInterval(TimeInterval(m * 60))
        sleepEnds = end
        sleepTask = Task { [weak self] in
            while !Task.isCancelled {
                let left = end.timeIntervalSinceNow
                guard let self else { return }
                if left <= 0 {
                    self.fallAsleep()
                    return
                }
                if left < Self.sleepFade { self.player.volume = Float(max(0.05, left / Self.sleepFade)) }
                try? await Task.sleep(for: .milliseconds(250))
            }
        }
    }

    private static let sleepFade: TimeInterval = 10

    private func fallAsleep() {
        pause()
        player.volume = 1
        sleepTask = nil
        sleep = nil
        sleepEnds = nil
    }

    /// Stops and forgets the queue; the book stays open.
    func stop() {
        if playing { saveProgress(force: true) }
        playing = false
        player.removeAllItems()
        itemSeq = [:]
        queued = []
        generation += 1
    }

    /// The app is going to the background or closing.
    func flush() { saveProgress(force: true) }

    /// Back in the foreground: if another device read on meanwhile, continue
    /// from there. Not while reading here, which is the newer place anyway.
    func refresh() async {
        guard !playing, opening == nil, let client, let key = book?.key,
              let p = try? await client.book(key).progress, !playing, book?.key == key else { return }
        if p.seq != seq, p.seq != savedSeq {
            savedSeq = p.seq
            jump(to: p.seq, play: false)
        }
    }

    // MARK: The queue

    private func start(at s: Int) {
        player.removeAllItems()
        itemSeq = [:]
        queued = []
        generation += 1
        Task {
            // A picture or an empty line is skipped.
            guard let first = await speakable(from: s) else {
                playing = false
                return
            }
            seq = first
            fill()
        }
    }

    private func fill() {
        guard !filling, let client, let key = book?.key else { return }
        filling = true
        let gen = generation
        Task {
            defer { filling = false }
            var failures = 0
            while gen == generation, queued.count < Self.lookahead {
                let next: Int?
                if let last = queued.last { next = await speakable(after: last) } else { next = await speakable(from: seq) }
                guard let next, gen == generation else { break }
                do {
                    let item = try await item(for: next, key: key, client: client)
                    guard gen == generation else { return }
                    player.insert(item, after: nil)
                    itemSeq[ObjectIdentifier(item)] = next
                    queued.append(next)
                    if failures > 0 {
                        failures = 0
                        error = nil
                    }
                    if playing, player.timeControlStatus != .playing { player.play() }
                } catch CloudError.unauthorized {
                    error = CloudError.unauthorized.localizedDescription
                    pause()
                    return
                } catch {
                    // Offline, or the voice service turning requests away for a while: the
                    // sentences already queued keep playing meanwhile, so keep trying.
                    failures += 1
                    guard failures < Self.fillTries else {
                        self.error = "无法朗读第 \(next + 1) 句：\(error.localizedDescription)"
                        if queued.count <= 1 { pause() }
                        return
                    }
                    if queued.count <= 1 { self.error = "语音服务暂时不可用，正在重试…" }
                    try? await Task.sleep(for: Self.fillRetryWait)
                }
            }
        }
    }

    private func item(for s: Int, key: String, client: CloudClient) async throws -> AVPlayerItem {
        let clip = try await client.clip(key, s)
        let file = try await ClipCache.file(for: clip.url, client: client)
        let item = AVPlayerItem(url: file)
        item.audioTimePitchAlgorithm = .timeDomain
        return item
    }

    private func currentItemChanged() {
        guard let item = player.currentItem, let s = itemSeq[ObjectIdentifier(item)] else {
            // Ran out (the sentence that just ended is still the one in `queued`; a jump
            // empties it): the end of the book, or the queue could not keep up.
            if playing, queued == [seq], !filling {
                Task {
                    if await speakable(after: seq) == nil {
                        playing = false
                        saveProgress(force: true)
                        updateNowPlaying()
                    } else {
                        start(at: seq + 1)
                    }
                }
            }
            return
        }
        let chapterBefore = chapter?.idx
        seq = s
        if let i = queued.firstIndex(of: s) { queued.removeFirst(i) }
        // "At the end of this chapter": the next one has just begun.
        if sleep == .endOfChapter, chapterBefore != nil, chapter?.idx != chapterBefore {
            fallAsleep()
            return
        }
        saveProgress(force: false)
        if chapter?.idx != chapterBefore { updateNowPlaying() }
        if let idx = chapter?.idx { Task { _ = await chapterText(idx) } }
        fill()
    }

    // MARK: Finding sentences

    private func sentence(_ s: Int) async -> Sentence? {
        guard let idx = outline?.chapter(of: s)?.idx, let text = await chapterText(idx) else { return nil }
        return text.sentences.first { $0.seq == s }
    }

    /// The first sentence at or after `s` that has something to say.
    private func speakable(from s: Int) async -> Int? {
        guard let total = outline?.total else { return nil }
        var s = s
        while s < total {
            guard let idx = outline?.chapter(of: s)?.idx, let text = await chapterText(idx) else { return nil }
            if let hit = text.sentences.first(where: { $0.seq >= s && $0.speak }) { return hit.seq }
            // Nothing more in this chapter: go on with the next.
            guard let ch = outline?.chapter(of: s) else { return nil }
            s = ch.firstSeq + ch.count
        }
        return nil
    }

    private func speakable(after s: Int) async -> Int? { await speakable(from: s + 1) }

    private func speakable(before s: Int) async -> Int? {
        var s = s - 1
        while s >= 0 {
            if let sen = await sentence(s), sen.speak { return s }
            s -= 1
        }
        return nil
    }

    // MARK: Position

    private func saveProgress(force: Bool) {
        guard let client, let key = book?.key, savedSeq != seq else { return }
        if !force, Date().timeIntervalSince(savedAt) < Self.saveEvery { return }
        let s = seq
        savedSeq = s
        savedAt = Date()
        Task { try? await client.saveProgress(key, seq: s) }
    }

    // MARK: System integration

    private func activateSession() {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .spokenAudio)
        try? session.setActive(true)
    }

    private func interrupted(_ info: [AnyHashable: Any]?) {
        guard let raw = info?[AVAudioSessionInterruptionTypeKey] as? UInt, let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
        switch type {
        case .began:
            if playing { pause() }
        case .ended:
            let options = (info?[AVAudioSessionInterruptionOptionKey] as? UInt).map(AVAudioSession.InterruptionOptions.init)
            if options?.contains(.shouldResume) == true { play() }
        @unknown default:
            break
        }
    }

    private func setUpRemoteCommands() {
        let c = MPRemoteCommandCenter.shared()
        c.playCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.play() }
            return .success
        }
        c.pauseCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.pause() }
            return .success
        }
        c.togglePlayPauseCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.toggle() }
            return .success
        }
        // Headphones' double and triple press: the next and the previous sentence.
        c.nextTrackCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.next() }
            return .success
        }
        c.previousTrackCommand.addTarget { [weak self] _ in
            Task { @MainActor in self?.previous() }
            return .success
        }
    }

    private func updateNowPlaying() {
        guard let book else {
            MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
            return
        }
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: chapter?.title ?? book.title,
            MPMediaItemPropertyArtist: book.authors.joined(separator: "、"),
            MPMediaItemPropertyAlbumTitle: book.title,
            MPNowPlayingInfoPropertyPlaybackRate: playing ? rate : 0,
            MPNowPlayingInfoPropertyDefaultPlaybackRate: rate,
        ]
        if let total = outline?.total, total > 0 {
            info[MPNowPlayingInfoPropertyPlaybackProgress] = Double(seq) / Double(total)
        }
        if let cover {
            info[MPMediaItemPropertyArtwork] = MPMediaItemArtwork(boundsSize: cover.size) { _ in cover }
        }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
    }
}

/// When to stop reading by itself.
enum SleepTimer: Equatable, Hashable {
    case minutes(Int)
    /// When the chapter being read is over.
    case endOfChapter

    static let choices: [SleepTimer] = [.minutes(15), .minutes(30), .minutes(45), .minutes(60), .minutes(90), .endOfChapter]

    var label: String {
        switch self {
        case .minutes(let m): return m < 60 || m % 60 != 0 ? "\(m) 分钟" : "\(m / 60) 小时"
        case .endOfChapter: return "本章结束时"
        }
    }
}

/// Downloaded clips, by the file name the cloud gives them (a hash of voice and text).
enum ClipCache {
    static let dir: URL = {
        let d = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("clips", isDirectory: true)
        try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        return d
    }()

    static func file(for path: String, client: CloudClient) async throws -> URL {
        let name = (path as NSString).lastPathComponent
        let file = dir.appendingPathComponent(name)
        if FileManager.default.fileExists(atPath: file.path) { return file }
        let data = try await client.data(path)
        try data.write(to: file, options: .atomic)
        return file
    }
}
