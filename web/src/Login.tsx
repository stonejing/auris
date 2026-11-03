import { useState } from "react";
import { api, asset } from "./api";

/** What to call this browser in the list of devices. */
function deviceName(): string {
  const ua = navigator.userAgent;
  const browser = /Edg\//.test(ua) ? "Edge" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : /Firefox\//.test(ua) ? "Firefox" : "浏览器";
  const os = /iPhone/.test(ua) ? "iPhone" : /iPad/.test(ua) ? "iPad" : /Android/.test(ua) ? "Android" : /Mac OS X/.test(ua) ? "Mac" : /Windows/.test(ua) ? "Windows" : "";
  return os ? `${os} 上的 ${browser}` : browser;
}

/** Auris Cloud, before this browser has logged in. */
export function Login() {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api.login(username.trim(), password, deviceName());
      window.location.reload();
    } catch (err) {
      setError((err as Error).message);
      setBusy(false);
    }
  };

  return (
    <div className="login-page">
      <div className="login-card">
        <img className="login-logo" src={asset("favicon.svg")} alt="" width={56} height={56} />
        <h1>Auris</h1>
        <p className="login-sub">登录后接着听你的书，进度和电脑、手机同步。</p>
        <form onSubmit={(e) => void submit(e)}>
          <label className="login-field">
            <span>用户名</span>
            <input autoComplete="username" autoCapitalize="none" autoFocus value={username} onChange={(e) => setUsername(e.target.value)} />
          </label>
          <label className="login-field">
            <span>密码</span>
            <input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
          </label>
          {error && <p className="login-error">{error}</p>}
          <button className="login-submit" type="submit" disabled={busy || !username.trim() || !password}>
            {busy ? "登录中…" : "登录"}
          </button>
        </form>
        <p className="login-foot">还没有账号？请管理员为你创建。</p>
      </div>
    </div>
  );
}
