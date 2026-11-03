import { useState } from "react";
import { api } from "./api";

/** A guess at what to call this browser in the list of devices. */
function deviceName(): string {
  const ua = navigator.userAgent;
  if (/iPhone/.test(ua)) return "iPhone 浏览器";
  if (/iPad/.test(ua)) return "iPad 浏览器";
  if (/Android/.test(ua)) return "Android 浏览器";
  if (/Mac OS X/.test(ua)) return "Mac 浏览器";
  if (/Windows/.test(ua)) return "Windows 浏览器";
  return "浏览器";
}

/** Auris Cloud, before this browser has logged in. */
export function Login() {
  const [password, setPassword] = useState("");
  const [device, setDevice] = useState(deviceName);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api.login(password, device.trim());
      window.location.reload();
    } catch (err) {
      setError((err as Error).message);
      setBusy(false);
    }
  };

  return (
    <div className="center-note">
      <form className="login" onSubmit={(e) => void submit(e)}>
        <div className="brand">
          <img src="/favicon.svg" alt="" width={32} height={32} />
          Auris
        </div>
        <p className="muted small">登录后，这个浏览器就能听云端书架上的书，进度和其他设备同步。</p>
        <label className="field">
          <span>密码</span>
          <input type="password" autoComplete="current-password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} />
        </label>
        <label className="field">
          <span>设备名称</span>
          <input value={device} onChange={(e) => setDevice(e.target.value)} />
        </label>
        {error && <p className="err small">{error}</p>}
        <button className="btn" type="submit" disabled={busy || password === ""}>
          {busy ? "登录中…" : "登录"}
        </button>
      </form>
    </div>
  );
}
