import SwiftUI

/// Logging in to Auris Cloud with an account an admin made. The server's
/// address is the default and folded away.
struct LoginView: View {
    @Environment(Account.self) private var account
    @State private var username = ""
    @State private var password = ""
    @State private var url = ""
    @State private var showServer = false
    @State private var busy = false
    @State private var error: String?
    @FocusState private var focus: Field?

    private enum Field { case username, password }

    var body: some View {
        ZStack {
            LinearGradient(
                colors: [Color("Accent").opacity(0.22), Color(.systemBackground), Color(.systemBackground)],
                startPoint: .top,
                endPoint: .bottom
            )
            .ignoresSafeArea()

            ScrollView {
                VStack(spacing: 28) {
                    header
                    fields
                    if let error {
                        Label(error, systemImage: "exclamationmark.circle.fill")
                            .font(.footnote)
                            .foregroundStyle(.red)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    loginButton
                    server
                    Text("还没有账号？请管理员为你创建。")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 28)
                .padding(.top, 72)
                .padding(.bottom, 32)
                .frame(maxWidth: 440)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .onAppear {
            if username.isEmpty { username = account.username }
            if url.isEmpty, account.savedURL != Account.defaultURL { url = account.savedURL }
        }
    }

    private var header: some View {
        VStack(spacing: 14) {
            Image("Logo")
                .resizable()
                .frame(width: 76, height: 76)
                .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                .shadow(color: Color("Accent").opacity(0.35), radius: 12, y: 6)
            Text("Auris")
                .font(.system(size: 34, weight: .semibold, design: .serif))
            Text("登录后接着听你的书，\n进度和电脑、网页同步。")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
        }
    }

    private var fields: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Image(systemName: "person").foregroundStyle(.secondary).frame(width: 20)
                TextField("用户名", text: $username)
                    .textContentType(.username)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.next)
                    .focused($focus, equals: .username)
                    .onSubmit { focus = .password }
            }
            .padding(.vertical, 15)
            Divider().padding(.leading, 32)
            HStack(spacing: 12) {
                Image(systemName: "lock").foregroundStyle(.secondary).frame(width: 20)
                SecureField("密码", text: $password)
                    .textContentType(.password)
                    .submitLabel(.go)
                    .focused($focus, equals: .password)
                    .onSubmit { Task { await login() } }
            }
            .padding(.vertical, 15)
        }
        .padding(.horizontal, 16)
        .background(.background, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color.secondary.opacity(0.18)))
    }

    private var loginButton: some View {
        Button {
            Task { await login() }
        } label: {
            ZStack {
                Text("登录").opacity(busy ? 0 : 1)
                if busy { ProgressView().tint(.white) }
            }
            .font(.headline)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 15)
            .foregroundStyle(.white)
            .background(Color("Accent"), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .disabled(busy || username.trimmingCharacters(in: .whitespaces).isEmpty || password.isEmpty)
        .opacity(busy || username.isEmpty || password.isEmpty ? 0.55 : 1)
    }

    private var server: some View {
        DisclosureGroup(isExpanded: $showServer) {
            TextField(Account.defaultURL, text: $url)
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .font(.footnote)
                .padding(12)
                .background(.background, in: RoundedRectangle(cornerRadius: 10))
                .padding(.top, 8)
        } label: {
            Text("服务器").font(.footnote).foregroundStyle(.secondary)
        }
        .tint(.secondary)
    }

    private func login() async {
        guard !busy else { return }
        focus = nil
        busy = true
        error = nil
        defer { busy = false }
        do {
            try await account.login(username: username, password: password, url: url)
        } catch {
            self.error = error.localizedDescription
        }
    }
}
