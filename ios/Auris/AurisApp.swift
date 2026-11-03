import SwiftUI

@main
struct AurisApp: App {
    @State private var account = Account()
    @State private var reader = Reader()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            Group {
                if let client = account.client {
                    LibraryView(client: client)
                } else {
                    LoginView()
                }
            }
            .environment(account)
            .environment(reader)
            .tint(Color("Accent"))
            #if DEBUG
            .task { await DebugLaunch.logIn(account) }
            #endif
        }
        .onChange(of: phase) { _, now in
            if now == .background { reader.flush() }
            if now == .active { Task { await reader.refresh() } }
        }
    }
}
