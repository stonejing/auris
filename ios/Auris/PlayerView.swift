import SwiftUI

/// A book's text with the sentence being read marked, and the controls.
struct PlayerView: View {
    let book: Book
    let client: CloudClient
    @Environment(Reader.self) private var reader
    @State private var showChapters = false
    /// Keep the sentence being read in view; off while the reader scrolls around.
    @State private var follow = true

    private var open: Bool { reader.book?.key == book.key }

    var body: some View {
        VStack(spacing: 0) {
            if open, let ch = reader.chapter {
                ChapterTextView(chapter: ch, follow: $follow)
            } else if let error = reader.error {
                ContentUnavailableView("打不开这本书", systemImage: "exclamationmark.triangle", description: Text(error))
            } else {
                Spacer()
                ProgressView()
                Spacer()
            }
            if open {
                ControlsView(showChapters: $showChapters, follow: $follow)
            }
        }
        .navigationTitle(open ? (reader.chapter?.title ?? book.title) : book.title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) { TextSizeMenu() }
        }
        .task(id: book.key) { await reader.open(book.key, client: client) }
        .sheet(isPresented: $showChapters) {
            ChapterList { seq in
                showChapters = false
                follow = true
                reader.jump(to: seq)
            }
            .presentationDetents([.medium, .large])
        }
    }
}

struct ChapterTextView: View {
    let chapter: ChapterInfo
    @Binding var follow: Bool
    @Environment(Reader.self) private var reader

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                if let text = reader.chapters[chapter.idx] {
                    LazyVStack(alignment: .leading, spacing: 14) {
                        ForEach(Array(text.paras.enumerated()), id: \.offset) { i, para in
                            ParaView(para: para, current: reader.seq)
                                .id(i)
                                .onTapGesture {
                                    if let s = para.sentences.first(where: \.speak)?.seq {
                                        follow = true
                                        reader.jump(to: s, play: true)
                                    }
                                }
                        }
                    }
                    .padding(.horizontal, 20)
                    .padding(.vertical, 16)
                } else {
                    ProgressView().padding(.top, 80)
                }
            }
            .simultaneousGesture(DragGesture().onChanged { _ in follow = false })
            .onChange(of: reader.seq) { _, _ in scroll(proxy) }
            .onChange(of: follow) { _, on in if on { scroll(proxy) } }
            .onAppear { scroll(proxy, animated: false) }
            .overlay(alignment: .bottomTrailing) {
                if !follow {
                    Button {
                        follow = true
                    } label: {
                        Label("回到当前句", systemImage: "scope").font(.footnote)
                    }
                    .buttonStyle(.borderedProminent)
                    .padding(12)
                }
            }
        }
    }

    private func scroll(_ proxy: ScrollViewProxy, animated: Bool = true) {
        guard follow, let text = reader.chapters[chapter.idx],
              let i = text.paras.firstIndex(where: { $0.sentences.contains { $0.seq == reader.seq } }) else { return }
        if animated {
            withAnimation(.easeInOut(duration: 0.3)) { proxy.scrollTo(i, anchor: UnitPoint(x: 0, y: 0.35)) }
        } else {
            proxy.scrollTo(i, anchor: UnitPoint(x: 0, y: 0.35))
        }
    }
}

/// The reading text's size, chosen in the player's "Aa" menu and kept on this device.
enum TextSize: Int, CaseIterable, Identifiable {
    case small = 16, medium = 18, large = 21, larger = 24

    var id: Int { rawValue }
    var label: String {
        switch self {
        case .small: return "小"
        case .medium: return "中"
        case .large: return "大"
        case .larger: return "特大"
        }
    }

    static let key = "readerTextSize"
}

struct TextSizeMenu: View {
    @AppStorage(TextSize.key) private var size = TextSize.medium.rawValue

    var body: some View {
        Menu {
            Picker("字号", selection: $size) {
                ForEach(TextSize.allCases) { Text($0.label).tag($0.rawValue) }
            }
        } label: {
            Image(systemName: "textformat.size")
        }
    }
}

struct ParaView: View {
    let para: Para
    let current: Int
    @AppStorage(TextSize.key) private var size = TextSize.medium.rawValue

    // The system font: PingFang for Chinese, with its own full-width punctuation.
    // (A "serif" design only changes the Latin letters and leaves brackets and
    // quotes half-width next to sans-serif Chinese.)
    var body: some View {
        switch para.kind {
        case "image":
            Label("插图", systemImage: "photo").font(.footnote).foregroundStyle(.secondary)
        case "heading":
            Text(attributed).font(.system(size: CGFloat(size) * 1.2, weight: .semibold)).lineSpacing(CGFloat(size) * 0.3)
        default:
            Text(attributed).font(.system(size: CGFloat(size))).lineSpacing(CGFloat(size) * 0.55).kerning(0.3)
        }
    }

    /// ASCII brackets touching Chinese (`从利益 (也包括…) 的`) shown full-width, as
    /// Chinese typesetting has them; the spaces around them go too.
    private static let openBracket = try! NSRegularExpression(pattern: #"\s?\((?=\p{Han})"#)
    private static let closeBracket = try! NSRegularExpression(pattern: #"(?<=\p{Han})\)\s?"#)

    static func widenBrackets(_ text: String) -> String {
        guard text.contains("(") || text.contains(")") else { return text }
        var s = text
        s = openBracket.stringByReplacingMatches(in: s, range: NSRange(s.startIndex..., in: s), withTemplate: "（")
        s = closeBracket.stringByReplacingMatches(in: s, range: NSRange(s.startIndex..., in: s), withTemplate: "）")
        return s
    }

    private var attributed: AttributedString {
        var out = AttributedString()
        for s in para.sentences {
            var part = AttributedString(Self.widenBrackets(s.text))
            if s.seq == current {
                part.backgroundColor = Color("Accent").opacity(0.18)
                part.foregroundColor = Color("Accent")
            }
            out += part
        }
        return out
    }
}

struct ControlsView: View {
    @Binding var showChapters: Bool
    @Binding var follow: Bool
    @Environment(Reader.self) private var reader

    private static let rates = [0.8, 1.0, 1.2, 1.4, 1.6, 1.8, 2.0, 2.5]

    var body: some View {
        VStack(spacing: 10) {
            if let error = reader.error {
                Text(error).font(.caption).foregroundStyle(.red).lineLimit(2)
            }
            if let total = reader.outline?.total, total > 0 {
                ProgressView(value: Double(reader.seq + 1), total: Double(total)).tint(Color("Accent"))
                HStack {
                    Text("\(reader.seq + 1) / \(total)")
                    Spacer()
                    SleepCountdown()
                    Spacer()
                    Text("\(Int((Double(reader.seq + 1) / Double(total) * 100).rounded()))%")
                }
                .font(.caption2.monospacedDigit())
                .foregroundStyle(.secondary)
            }
            HStack {
                Button { showChapters = true } label: { Image(systemName: "list.bullet") }
                Spacer()
                SleepMenu()
                Spacer()
                Button { follow = true; reader.previous() } label: { Image(systemName: "backward.end.fill") }
                Spacer()
                Button { follow = true; reader.toggle() } label: {
                    Image(systemName: reader.playing ? "pause.circle.fill" : "play.circle.fill").font(.system(size: 52))
                }
                Spacer()
                Button { follow = true; reader.next() } label: { Image(systemName: "forward.end.fill") }
                Spacer()
                Menu {
                    ForEach(Self.rates, id: \.self) { r in
                        Button { reader.setRate(r) } label: {
                            if abs(r - reader.rate) < 0.01 { Label(rateText(r), systemImage: "checkmark") } else { Text(rateText(r)) }
                        }
                    }
                } label: {
                    Text(rateText(reader.rate)).font(.callout.monospacedDigit())
                }
            }
            .font(.title2)
        }
        .padding(.horizontal, 24)
        .padding(.top, 10)
        .padding(.bottom, 6)
        .background(.bar)
    }

    private func rateText(_ r: Double) -> String { String(format: "%.1f×", r) }
}

/// The moon button: stop reading after a while, or at the end of the chapter.
struct SleepMenu: View {
    @Environment(Reader.self) private var reader

    var body: some View {
        Menu {
            ForEach(SleepTimer.choices, id: \.self) { t in
                Button {
                    reader.setSleep(t)
                } label: {
                    if reader.sleep == t { Label(t.label, systemImage: "checkmark") } else { Text(t.label) }
                }
            }
            if reader.sleep != nil {
                Divider()
                Button("关闭定时", role: .destructive) { reader.setSleep(nil) }
            }
        } label: {
            Image(systemName: reader.sleep == nil ? "moon.zzz" : "moon.zzz.fill")
        }
    }
}

/// How long the sleep timer has left, under the progress bar.
struct SleepCountdown: View {
    @Environment(Reader.self) private var reader

    var body: some View {
        if let end = reader.sleepEnds {
            TimelineView(.periodic(from: .now, by: 1)) { context in
                let left = max(0, Int(end.timeIntervalSince(context.date).rounded(.up)))
                Label(String(format: "%d:%02d", left / 60, left % 60), systemImage: "moon.fill")
                    .foregroundStyle(Color("Accent"))
            }
        } else if reader.sleep == .endOfChapter {
            Label("本章结束时停止", systemImage: "moon.fill").foregroundStyle(Color("Accent"))
        }
    }
}

struct ChapterList: View {
    let onPick: (Int) -> Void
    @Environment(Reader.self) private var reader

    var body: some View {
        NavigationStack {
            ScrollViewReader { proxy in
                List(reader.outline?.chapters ?? []) { ch in
                    Button {
                        onPick(ch.firstSeq)
                    } label: {
                        HStack {
                            Text(ch.title)
                                .padding(.leading, CGFloat(ch.level) * 16)
                                .foregroundStyle(ch.idx == reader.chapter?.idx ? Color("Accent") : .primary)
                            Spacer()
                            if ch.idx == reader.chapter?.idx { Image(systemName: "speaker.wave.2.fill").foregroundStyle(Color("Accent")) }
                        }
                    }
                    .id(ch.idx)
                }
                .onAppear { if let i = reader.chapter?.idx { proxy.scrollTo(i, anchor: .center) } }
            }
            .navigationTitle("目录")
            .navigationBarTitleDisplayMode(.inline)
        }
    }
}
