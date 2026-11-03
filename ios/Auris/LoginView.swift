import SwiftUI

struct LoginView: View {
    @Environment(Account.self) private var account
    @State private var url = ""
    @State private var password = ""
    @State private var device = Account.deviceName
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("地址", text: $url)
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    SecureField("密码", text: $password)
                    TextField("设备名称", text: $device)
                } footer: {
                    Text("登录 Auris Cloud 后，就能听云端书架上的书，进度和电脑、网页同步。")
                }
                if let error {
                    Section { Text(error).foregroundStyle(.red) }
                }
                Section {
                    Button {
                        Task { await login() }
                    } label: {
                        HStack {
                            Text(busy ? "登录中…" : "登录")
                            if busy { Spacer(); ProgressView() }
                        }
                    }
                    .disabled(busy || password.isEmpty || url.isEmpty)
                }
            }
            .navigationTitle("Auris")
            .onAppear { if url.isEmpty { url = account.savedURL } }
        }
    }

    private func login() async {
        busy = true
        error = nil
        defer { busy = false }
        do {
            try await account.login(url: url, password: password, device: device)
        } catch {
            self.error = error.localizedDescription
        }
    }
}
