import SwiftUI

/// The cloud shelf: books being listened to first, then the rest.
struct LibraryView: View {
    let client: CloudClient
    @Environment(Account.self) private var account
    @Environment(Reader.self) private var reader
    @State private var books: [Book]?
    @State private var error: String?
    @State private var path: [Book] = []

    private var listening: [Book] {
        (books ?? []).filter { $0.progress != nil }.sorted { ($0.progress?.updatedAt ?? "") > ($1.progress?.updatedAt ?? "") }
    }

    private var others: [Book] { (books ?? []).filter { $0.progress == nil } }

    var body: some View {
        NavigationStack(path: $path) {
            List {
                if let error {
                    Section { Text(error).foregroundStyle(.red) }
                }
                if !listening.isEmpty {
                    Section("继续收听") { ForEach(listening) { row($0) } }
                }
                if !others.isEmpty {
                    Section("云端书架") { ForEach(others) { row($0) } }
                }
                if books?.isEmpty == true {
                    Section {
                        Text("云端书架还是空的。在电脑上的 Auris 里登录云同步，听过的书会出现在这里。")
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .overlay {
                if books == nil && error == nil { ProgressView() }
            }
            .navigationTitle("书架")
            .navigationDestination(for: Book.self) { PlayerView(book: $0, client: client) }
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Text(account.username.isEmpty ? "已登录" : "已登录：\(account.username)")
                        Button("退出登录", role: .destructive) {
                            reader.stop()
                            Task { await account.logout() }
                        }
                    } label: {
                        Image(systemName: "person.crop.circle")
                    }
                }
            }
            .refreshable { await load() }
            .task { await load() }
            .safeAreaInset(edge: .bottom) {
                if let open = reader.book, path.last?.key != open.key {
                    NowPlayingBar {
                        if let b = books?.first(where: { $0.key == open.key }) { path.append(b) }
                    }
                }
            }
        }
    }

    private func row(_ b: Book) -> some View {
        NavigationLink(value: b) {
            HStack(spacing: 12) {
                CoverView(key: b.key, hasCover: b.hasCover, client: client)
                    .frame(width: 44, height: 62)
                VStack(alignment: .leading, spacing: 4) {
                    Text(b.title).font(.body).lineLimit(2)
                    Text(b.authors.joined(separator: "、")).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    if let p = b.progress {
                        ProgressView(value: p.fraction).tint(Color("Accent"))
                    }
                }
            }
        }
    }

    private func load() async {
        do {
            books = try await client.books()
            error = nil
            #if DEBUG
            if DebugLaunch.open, path.isEmpty, let first = books?.first {
                path.append(first)
                if DebugLaunch.play {
                    await reader.open(first.key, client: client)
                    reader.play()
                    if let m = DebugLaunch.env["AURIS_TEST_SLEEP"].flatMap(Int.init) { reader.setSleep(.minutes(m)) }
                }
            }
            #endif
        } catch CloudError.unauthorized {
            account.forget()
        } catch {
            self.error = error.localizedDescription
        }
    }
}

/// The book being read, at the bottom of the shelf.
struct NowPlayingBar: View {
    @Environment(Reader.self) private var reader
    let open: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            if let cover = reader.cover {
                Image(uiImage: cover).resizable().scaledToFill().frame(width: 36, height: 50).clipShape(RoundedRectangle(cornerRadius: 4))
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(reader.book?.title ?? "").font(.subheadline).lineLimit(1)
                Text(reader.chapter?.title ?? "").font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            Button {
                reader.toggle()
            } label: {
                Image(systemName: reader.playing ? "pause.fill" : "play.fill").font(.title2)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(.bar)
        .contentShape(Rectangle())
        .onTapGesture(perform: open)
    }
}

/// A book's cover, fetched once per launch.
struct CoverView: View {
    let key: String
    let hasCover: Bool
    let client: CloudClient
    @State private var image: UIImage?

    private static let cache = NSCache<NSString, UIImage>()

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 4).fill(Color.secondary.opacity(0.15))
            if let image {
                Image(uiImage: image).resizable().scaledToFill()
            } else {
                Image(systemName: "book.closed").foregroundStyle(.secondary)
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 4))
        .task(id: key) {
            guard hasCover else { return }
            if let hit = Self.cache.object(forKey: key as NSString) {
                image = hit
                return
            }
            if let data = try? await client.cover(key), let img = UIImage(data: data) {
                Self.cache.setObject(img, forKey: key as NSString)
                image = img
            }
        }
    }
}
