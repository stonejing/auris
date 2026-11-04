import { type ReactNode, useEffect, useRef, useState } from "react";
import {
  api,
  caps,
  type CloudDevice,
  type CloudUser,
  type Me,
  type SyncStatus,
  type ConfigPatch,
  type ConfigView,
  type Lang,
  type LibrariesView,
  type LarkEngine,
  type LibraryInfo,
  type SettingsView,
  type TestResult,
} from "./api";
import { marksEnabled, setMarksEnabled } from "./HappyPath";
import { furiganaEnabled, setFuriganaEnabled } from "./prefs";
import { Icon } from "./icons";

/** On Auris Cloud there is nothing of the desktop's to set up; there are accounts instead. */
const CLOUD_SECTIONS = [
  { id: "account", label: "账号" },
  { id: "voice", label: "朗读与声音" },
  { id: "reading", label: "阅读" },
  { id: "devices", label: "设备" },
];

const ADMIN_SECTIONS = [...CLOUD_SECTIONS, { id: "users", label: "用户管理" }];

const DESKTOP_SECTIONS = [
  { id: "voice", label: "朗读与声音" },
  { id: "reading", label: "阅读" },
  { id: "cloud", label: "云同步" },
  { id: "library", label: "书库" },
  { id: "papers", label: "论文与笔记" },
  { id: "translate", label: "翻译" },
  { id: "happypath", label: "Happy Path" },
  { id: "lark", label: "语音服务" },
  { id: "network", label: "局域网访问" },
  { id: "storage", label: "存储与缓存" },
  { id: "about", label: "关于" },
];

const LANG_LABEL: Record<Lang, string> = { zh: "中文", en: "English", ja: "日本語" };

function bytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 ** 2) return `${(n / 1024).toFixed(0)} KB`;
  if (n < 1024 ** 3) return `${(n / 1024 ** 2).toFixed(1)} MB`;
  return `${(n / 1024 ** 3).toFixed(2)} GB`;
}

export function SettingsPage({
  settings,
  onSettingsChange,
  onBack,
  onBeforePreview,
}: {
  settings: SettingsView | null;
  onSettingsChange: (patch: Partial<SettingsView["settings"]>) => void;
  onBack: () => void;
  /** Called before a voice preview plays, so it does not talk over the book. */
  onBeforePreview: () => void;
}) {
  const [cfg, setCfg] = useState<ConfigView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [active, setActive] = useState("voice");
  const mainRef = useRef<HTMLDivElement>(null);

  const [me, setMe] = useState<Me | null>(null);

  useEffect(() => {
    if (caps.desktop) api.config().then(setCfg, (e: Error) => setError(e.message));
    else api.me().then(setMe, (e: Error) => setError(e.message));
  }, []);

  const sections = caps.desktop ? DESKTOP_SECTIONS : me?.admin ? ADMIN_SECTIONS : CLOUD_SECTIONS;

  useEffect(() => {
    if (!toast) return;
    const id = window.setTimeout(() => setToast(null), 2200);
    return () => window.clearTimeout(id);
  }, [toast]);

  // Highlight the section being read in the left nav.
  useEffect(() => {
    const root = mainRef.current;
    if (!root || (!cfg && caps.desktop)) return;
    const obs = new IntersectionObserver(
      (entries) => {
        const top = entries.filter((e) => e.isIntersecting).sort((a, b) => a.boundingClientRect.top - b.boundingClientRect.top)[0];
        if (top) setActive(top.target.id.replace("set-", ""));
      },
      { root, rootMargin: "0px 0px -60% 0px" },
    );
    root.querySelectorAll("section[id^=set-]").forEach((el) => obs.observe(el));
    return () => obs.disconnect();
  }, [cfg]);

  /** Saves a patch; returns whether it worked. */
  const save = async (patch: ConfigPatch, done = "已保存"): Promise<boolean> => {
    try {
      setCfg(await api.saveConfig(patch));
      setToast(done);
      return true;
    } catch (e) {
      setToast((e as Error).message);
      return false;
    }
  };

  const jump = (id: string) => {
    mainRef.current?.querySelector(`#set-${id}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
  };

  return (
    <div className="settings-page">
      <header className="settings-top">
        <button className="icon-btn" onClick={onBack} aria-label="返回书库" title="返回书库">
          <Icon name="back" />
        </button>
        <h1>设置</h1>
      </header>
      <nav className="settings-nav" aria-label="设置分类">
        {sections.map((s) => (
          <button key={s.id} className={active === s.id ? "side-item on" : "side-item"} onClick={() => jump(s.id)}>
            <span className="side-label">{s.label}</span>
          </button>
        ))}
      </nav>
      <div className="settings-main" ref={mainRef}>
        {cfg?.restart_needed && (
          <div className="banner">
            <Icon name="info" />
            <span>部分设置已保存，需要关闭并重新打开 Auris 才会生效。</span>
          </div>
        )}
        {error && <div className="banner err">无法读取设置：{error}</div>}

        {!caps.desktop && (
          <Section id="account" title="账号">
            <CloudAccount me={me} onToast={setToast} />
          </Section>
        )}

        <Section id="voice" title="朗读与声音" desc="每句话按它的语言选声音。改动立即生效，并同步到你的其他设备。">
          {settings ? (
            <VoiceSettings settings={settings} onChange={onSettingsChange} onBeforePreview={onBeforePreview} onError={setToast} />
          ) : (
            <p className="muted small">加载中…</p>
          )}
        </Section>

        <Section id="reading" title="阅读" desc="只影响这台设备上的显示。">
          <ReadingSettings />
        </Section>

        {!caps.desktop && (
          <Section id="devices" title="设备" desc="用你的账号登录过的设备。退出一台设备后，它要重新输入密码才能再用。">
            <CloudDevices onToast={setToast} />
          </Section>
        )}

        {me?.admin && (
          <Section id="users" title="用户管理" desc="每个用户有自己的书架、进度和笔记，互相看不到。没有公开注册，账号只能在这里创建。">
            <CloudUsers me={me} onToast={setToast} />
          </Section>
        )}

        {cfg && (
          <>
            <Section
              id="cloud"
              title="云同步"
              desc="登录 Auris Cloud 后，听过的书、整本预生成的书和手动放上去的书会传到云端书架；进度、笔记、每本书的语速和声音设置在所有设备间同步，预生成好的精品朗读也会上传，网页版和手机上都能听。在后台进行，断网时攒着，联网后自动补上。"
            >
              <CloudSync onToast={setToast} />
            </Section>
            <Section id="library" title="书库" desc="可以添加多个 Calibre 书库，书库里的书会合在一起显示。Auris 只读取书库，从不修改它。改动立即生效。">
              <LibrarySettings
                cfg={cfg}
                onToast={setToast}
                onLibraries={(v) => setCfg((c) => (c ? { ...c, libraries: v.libraries } : c))}
              />
            </Section>
            <Section
              id="papers"
              title="论文与笔记"
              desc="论文从 Zotero 读取（只读）。读论文时记的笔记和查过的词，每篇写成 Obsidian 里的一个 Markdown 文件，只改其中 Auris 的那一段。保存后立即生效。"
            >
              <PaperSettings cfg={cfg} save={save} />
            </Section>
            <Section id="translate" title="翻译" desc="划词翻译用 Gemini。结果缓存在本地，同一段只请求一次。保存后立即生效。">
              <TranslateSettings cfg={cfg} save={save} />
            </Section>
            <Section
              id="happypath"
              title="Happy Path 生词本"
              desc="英文书里点一个词，连同它所在的那一句交给 Happy Path：当场看释义，词进入复习队列。只发送这个词和这一句。保存后立即生效。"
            >
              <HappyPathSettings cfg={cfg} save={save} />
            </Section>
            <Section
              id="lark"
              title="语音服务（Lark）"
              desc="精品朗读由本机的 Lark 语音服务（CosyVoice、Qwen3-TTS 等模型）在后台为整本书预先生成；Lark 的模型和声音也能在朗读设置里选作边听边生成的声音。Edge 语音由 Auris 直接联网合成，不需要 Lark。重启后生效。"
            >
              <NarratorSettings cfg={cfg} save={save} />
            </Section>
            <Section id="network" title="局域网访问" desc="打开后，同一网络里的手机可以用浏览器听书。重启后生效。">
              <NetworkSettings cfg={cfg} save={save} />
            </Section>
            <Section id="storage" title="存储与缓存">
              <StorageSettings cfg={cfg} onChanged={() => api.config().then(setCfg)} onToast={setToast} />
            </Section>
            <Section id="about" title="关于">
              <About cfg={cfg} />
            </Section>
          </>
        )}
      </div>
      {toast && <div className="toast">{toast}</div>}
    </div>
  );
}

/** How long ago an RFC 3339 time was, roughly. */
function ago(at: string): string {
  const secs = Math.max(0, (Date.now() - Date.parse(at)) / 1000);
  if (secs < 60) return "刚刚";
  if (secs < 3600) return `${Math.round(secs / 60)} 分钟前`;
  if (secs < 86400) return `${Math.round(secs / 3600)} 小时前`;
  return `${Math.round(secs / 86400)} 天前`;
}

/** The desktop app's link to Auris Cloud: log in, see how it is going, log out. */
function CloudSync({ onToast }: { onToast: (m: string) => void }) {
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    const load = () => api.syncStatus().then((s) => alive && setStatus(s), () => undefined);
    void load();
    const timer = window.setInterval(load, 5000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, []);

  const login = async () => {
    setBusy(true);
    try {
      setStatus(await api.syncLogin(url.trim(), username.trim(), password, "Windows 上的 Auris"));
      setPassword("");
      onToast("已登录，开始同步");
    } catch (e) {
      onToast((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const logout = async () => {
    await api.syncLogout();
    setStatus(await api.syncStatus());
    onToast("已退出云同步");
  };

  if (!status) return <p className="muted small">加载中…</p>;
  if (!status.url) {
    return (
      <>
        <Row label="用户名">
          <input value={username} autoComplete="username" onChange={(e) => setUsername(e.target.value)} />
        </Row>
        <Row label="密码">
          <input type="password" value={password} autoComplete="current-password" onChange={(e) => setPassword(e.target.value)} />
        </Row>
        <details className="set-more">
          <summary>服务器地址</summary>
          <Row label="地址" hint="一般不用改">
            <input value={url} placeholder={status.default_url} onChange={(e) => setUrl(e.target.value)} />
          </Row>
        </details>
        <div className="set-row">
          <button className="btn" disabled={busy || !username.trim() || !password} onClick={() => void login()}>
            {busy ? "登录中…" : "登录并开始同步"}
          </button>
        </div>
      </>
    );
  }
  let state: string;
  if (status.error) state = status.error;
  else if (status.last_ok) state = `${ago(status.last_ok)}同步过 · 云端书架 ${status.books} 本`;
  else state = "正在同步…";
  return (
    <>
      <Row label={status.user ? `已登录：${status.user}` : "已登录"} hint={status.url === status.default_url ? undefined : status.url}>
        <Status ok={!status.error && status.last_ok !== null} text={status.error ? "出错" : status.last_ok ? "已连接" : "连接中"} />
      </Row>
      <Row label="状态" hint={status.pending > 0 ? `${status.pending} 处改动等待上传` : undefined}>
        <span className={status.error ? "err small" : "small"}>{state}</span>
      </Row>
      {(status.clips.error || status.clips.on_cloud + status.clips.waiting > 0) && (
        <Row label="精品朗读" hint={status.clips.waiting > 0 ? `还有 ${status.clips.waiting} 句等待上传` : undefined}>
          <span className={status.clips.error ? "err small" : "small"}>{status.clips.error ?? `云端已有 ${status.clips.on_cloud} 句`}</span>
        </Row>
      )}
      <div className="set-row">
        <button className="btn-text" onClick={() => void api.syncNow().then(() => onToast("马上同步"))}>
          立即同步
        </button>
        <button className="btn-text" onClick={() => void logout()}>
          退出云同步
        </button>
      </div>
    </>
  );
}

/** On the cloud: who is logged in here, their password, logging out. */
function CloudAccount({ me, onToast }: { me: Me | null; onToast: (m: string) => void }) {
  const [old, setOld] = useState("");
  const [next, setNext] = useState("");
  const [busy, setBusy] = useState(false);

  const change = async () => {
    setBusy(true);
    try {
      await api.changePassword(old, next);
      setOld("");
      setNext("");
      onToast("密码已修改");
    } catch (e) {
      onToast((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const logout = () =>
    void api.logout().finally(() => {
      window.location.hash = "#/";
      window.location.reload();
    });

  return (
    <>
      <Row label="用户名" hint={me?.admin ? "管理员" : undefined}>
        <span>{me?.name ?? "…"}</span>
      </Row>
      <details className="set-more">
        <summary>修改密码</summary>
        <Row label="原密码">
          <input type="password" autoComplete="current-password" value={old} onChange={(e) => setOld(e.target.value)} />
        </Row>
        <Row label="新密码" hint="至少 8 位">
          <input type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />
        </Row>
        <div className="set-row">
          <button className="btn" disabled={busy || !old || next.length < 8} onClick={() => void change()}>
            修改密码
          </button>
        </div>
      </details>
      <div className="set-row">
        <button className="btn-text" onClick={logout}>
          退出登录
        </button>
      </div>
    </>
  );
}

/** On the cloud, for admins: every account; make, reset and delete them. */
function CloudUsers({ me, onToast }: { me: Me; onToast: (m: string) => void }) {
  const [users, setUsers] = useState<CloudUser[] | null>(null);
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [admin, setAdmin] = useState(false);
  const load = () => api.users().then(setUsers, (e: Error) => onToast(e.message));
  useEffect(() => {
    void load();
  }, []);

  const add = async () => {
    try {
      await api.addUser(name.trim(), password, admin);
      onToast(`已创建 ${name.trim()}`);
      setName("");
      setPassword("");
      setAdmin(false);
      void load();
    } catch (e) {
      onToast((e as Error).message);
    }
  };

  const reset = async (u: CloudUser) => {
    const pw = window.prompt(`给 ${u.name} 设一个新密码（至少 8 位）。他的其他设备会被退出登录。`);
    if (!pw) return;
    try {
      await api.editUser(u.id, { password: pw });
      onToast(`已重置 ${u.name} 的密码`);
      void load();
    } catch (e) {
      onToast((e as Error).message);
    }
  };

  const remove = async (u: CloudUser) => {
    if (!window.confirm(`删除 ${u.name}？他的书架、进度和笔记都会一起删除，不能恢复。`)) return;
    try {
      await api.removeUser(u.id);
      onToast(`已删除 ${u.name}`);
      void load();
    } catch (e) {
      onToast((e as Error).message);
    }
  };

  if (!users) return <p className="muted small">加载中…</p>;
  return (
    <>
      {users.map((u) => (
        <Row key={u.id} label={u.id === me.id ? `${u.name}（你）` : u.name} hint={`${u.admin ? "管理员 · " : ""}${u.books} 本书 · ${u.devices} 台设备`}>
          <div className="row-actions">
            <button className="btn-text" onClick={() => void reset(u)}>
              重置密码
            </button>
            {u.id !== me.id && (
              <button className="btn-text danger" onClick={() => void remove(u)}>
                删除
              </button>
            )}
          </div>
        </Row>
      ))}
      <details className="set-more">
        <summary>新建用户</summary>
        <Row label="用户名">
          <input value={name} onChange={(e) => setName(e.target.value)} />
        </Row>
        <Row label="密码" hint="至少 8 位，告诉对方后让他自己修改">
          <input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </Row>
        <Row label="管理员" hint="能管理所有用户">
          <Toggle checked={admin} onChange={setAdmin} />
        </Row>
        <div className="set-row">
          <button className="btn" disabled={!name.trim() || password.length < 8} onClick={() => void add()}>
            创建
          </button>
        </div>
      </details>
    </>
  );
}

/** On the cloud: every device that is logged in. */
function CloudDevices({ onToast }: { onToast: (m: string) => void }) {
  const [devices, setDevices] = useState<CloudDevice[] | null>(null);
  const load = () => api.devices().then(setDevices, (e: Error) => onToast(e.message));
  useEffect(() => {
    void load();
  }, []);

  const remove = async (d: CloudDevice) => {
    if (d.this) {
      await api.logout();
      window.location.reload();
      return;
    }
    await api.removeDevice(d.id);
    onToast(`已退出 ${d.name}`);
    void load();
  };

  if (!devices) return <p className="muted small">加载中…</p>;
  return (
    <>
      {devices.map((d) => (
        <Row key={d.id} label={d.this ? `${d.name}（这台）` : d.name} hint={`最近使用：${ago(d.last_seen)}`}>
          <button className="btn-text" onClick={() => void remove(d)}>
            退出
          </button>
        </Row>
      ))}
    </>
  );
}

function Section({ id, title, desc, children }: { id: string; title: string; desc?: string; children: ReactNode }) {
  return (
    <section id={`set-${id}`} className="set-section">
      <h2>{title}</h2>
      {desc && <p className="muted small set-desc">{desc}</p>}
      <div className="set-card">{children}</div>
    </section>
  );
}

function Row({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <div className="set-row">
      <div className="set-label">
        <div>{label}</div>
        {hint && <div className="muted small">{hint}</div>}
      </div>
      <div className="set-control">{children}</div>
    </div>
  );
}

type Save = (patch: ConfigPatch, done?: string) => Promise<boolean>;

function TestButton({ what }: { what: "gemini" | "lark" | "happypath" }) {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<TestResult | null>(null);
  const run = async () => {
    setBusy(true);
    setResult(null);
    try {
      setResult(await api.testService(what));
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="test">
      <button className="btn-text" disabled={busy} onClick={() => void run()}>
        {busy ? "测试中…" : "测试连接"}
      </button>
      {result && <span className={result.ok ? "ok small" : "err small"}>{result.message}</span>}
    </div>
  );
}

function Status({ ok, text }: { ok: boolean; text: string }) {
  return <span className={ok ? "chip-status ok" : "chip-status"}>{text}</span>;
}

function VoiceSettings({
  settings,
  onChange,
  onBeforePreview,
  onError,
}: {
  settings: SettingsView;
  onChange: (patch: Partial<SettingsView["settings"]>) => void;
  onBeforePreview: () => void;
  onError: (msg: string) => void;
}) {
  const [previewing, setPreviewing] = useState<Lang | null>(null);
  const audio = useRef<HTMLAudioElement | null>(null);
  const key = (l: Lang) => `voice_${l}` as const;

  useEffect(() => () => audio.current?.pause(), []);

  const preview = async (l: Lang, voice: string) => {
    onBeforePreview();
    audio.current?.pause();
    setPreviewing(l);
    try {
      const { url } = await api.previewVoice(voice, l);
      const a = new Audio(url);
      a.playbackRate = settings.settings.rate;
      audio.current = a;
      a.onended = () => setPreviewing(null);
      await a.play();
    } catch (e) {
      setPreviewing(null);
      onError((e as Error).message);
    }
  };

  return (
    <>
      {(["zh", "en", "ja"] as Lang[]).map((l) => {
        const voices = settings.voices.filter((v) => v.lang === l);
        if (voices.length === 0) return null;
        const current = settings.settings[key(l)] ?? settings.defaults[l];
        return (
          <Row key={l} label={`${LANG_LABEL[l]}声音`}>
            <div className="inline">
              <select value={current} onChange={(e) => onChange({ [key(l)]: e.target.value })}>
                {voices.map((v) => (
                  <option key={v.id} value={v.id}>
                    {v.name}
                  </option>
                ))}
              </select>
              <button className="btn-text" disabled={previewing !== null} onClick={() => void preview(l, current)}>
                {previewing === l ? "播放中…" : "试听"}
              </button>
            </div>
          </Row>
        );
      })}
      <Row label="默认语速" hint={`${settings.settings.rate.toFixed(1)}× · 单独调过语速的书保持自己的语速`}>
        <input
          type="range"
          min={0.5}
          max={3}
          step={0.1}
          value={settings.settings.rate}
          onChange={(e) => onChange({ rate: Number(e.target.value) })}
        />
      </Row>
      {caps.desktop && (
        <Row label="优先播放精品朗读" hint="已用 CosyVoice 预生成的句子用它播放，其余用上面的声音">
          <Toggle checked={settings.settings.narrated} onChange={(v) => onChange({ narrated: v })} />
        </Row>
      )}
    </>
  );
}

function ReadingSettings() {
  const [furigana, setFurigana] = useState(furiganaEnabled);
  return (
    <Row label="日语汉字注音" hint="在日语汉字上方显示假名读音。书里自带读音的用书里的，其余由词典自动标注，人名和生僻词偶尔会错">
      <Toggle
        checked={furigana}
        onChange={(v) => {
          setFuriganaEnabled(v);
          setFurigana(v);
        }}
      />
    </Row>
  );
}

function Toggle({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label?: string }) {
  return (
    <label className="toggle">
      <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} aria-label={label} />
      <span className="toggle-track" />
    </label>
  );
}

function LibrarySettings({
  cfg,
  onToast,
  onLibraries,
}: {
  cfg: ConfigView;
  onToast: (m: string) => void;
  onLibraries: (v: LibrariesView) => void;
}) {
  const [newPath, setNewPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [scanning, setScanning] = useState(false);

  /** Runs a library change; returns whether it worked. */
  const change = async (op: () => Promise<LibrariesView>, done: string): Promise<boolean> => {
    setBusy(true);
    try {
      onLibraries(await op());
      onToast(done);
      return true;
    } catch (e) {
      onToast((e as Error).message);
      return false;
    } finally {
      setBusy(false);
    }
  };

  const add = async () => {
    if (await change(() => api.addLibrary(newPath.trim()), "书库已添加")) setNewPath("");
  };

  const rescan = async () => {
    setScanning(true);
    try {
      await api.rescanLibrary();
      onToast("书库已重新读取");
    } catch (e) {
      onToast((e as Error).message);
    } finally {
      setScanning(false);
    }
  };

  return (
    <>
      {cfg.libraries.map((lib) => (
        <LibraryRow key={lib.id} lib={lib} busy={busy} change={change} />
      ))}
      {cfg.libraries.length === 0 && (
        <Row label="Calibre 书库" hint={<Status ok={false} text="还没有书库" />}>
          <span className="muted small">在下面填写书库文件夹</span>
        </Row>
      )}
      <Row label="添加书库" hint="Calibre 书库文件夹，也就是放 metadata.db 的那个">
        <div className="inline">
          <input
            className="text"
            value={newPath}
            placeholder="例如 D:\Books\English"
            onChange={(e) => setNewPath(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && newPath.trim() && void add()}
            spellCheck={false}
          />
          <button className="btn" disabled={busy || !newPath.trim()} onClick={() => void add()}>
            添加
          </button>
        </div>
      </Row>
      <Row label="重新读取书库" hint="在 Calibre 里加了书以后，不想等 30 秒可以点这里">
        <button className="btn-text" disabled={scanning} onClick={() => void rescan()}>
          {scanning ? "读取中…" : "立即读取"}
        </button>
      </Row>
    </>
  );
}

function LibraryRow({
  lib,
  busy,
  change,
}: {
  lib: LibraryInfo;
  busy: boolean;
  change: (op: () => Promise<LibrariesView>, done: string) => Promise<boolean>;
}) {
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(lib.name);
  const [path, setPath] = useState(lib.path);

  useEffect(() => {
    setName(lib.name);
    setPath(lib.path);
  }, [lib.name, lib.path]);

  const saveEdit = async () => {
    const edit = { name: name !== lib.name ? name : undefined, path: path !== lib.path ? path : undefined };
    if ((edit.name === undefined && edit.path === undefined) || (await change(() => api.editLibrary(lib.id, edit), "已保存"))) {
      setEditing(false);
    }
  };

  const remove = () => {
    const msg = `从 Auris 移除「${lib.name}」？\n\n只是不再显示它的书，Calibre 书库本身不受影响。收听进度和笔记会保留，以后重新添加这个文件夹就能恢复。`;
    if (window.confirm(msg)) void change(() => api.removeLibrary(lib.id), "书库已移除");
  };

  const status = lib.ok ? (
    <Status ok text={`${lib.books} 本书，其中 ${lib.importable} 本可以听`} />
  ) : (
    <Status ok={false} text="找不到 metadata.db" />
  );

  if (editing) {
    return (
      <Row label="编辑书库" hint={status}>
        <div className="inline">
          <input className="text" value={name} onChange={(e) => setName(e.target.value)} placeholder="名称" aria-label="书库名称" />
        </div>
        <div className="inline">
          <input className="text" value={path} onChange={(e) => setPath(e.target.value)} spellCheck={false} aria-label="书库文件夹" />
        </div>
        <div className="inline">
          <button className="btn" disabled={busy} onClick={() => void saveEdit()}>
            保存
          </button>
          <button className="btn-text" onClick={() => setEditing(false)}>
            取消
          </button>
        </div>
      </Row>
    );
  }
  return (
    <Row label={lib.name} hint={status}>
      <div className="lib-path muted small" title={lib.path}>
        {lib.path}
      </div>
      <div className="inline">
        <button className="btn-text small-btn" onClick={() => setEditing(true)}>
          重命名或换文件夹
        </button>
        <button className="btn-text small-btn danger" disabled={busy} onClick={remove}>
          移除
        </button>
      </div>
    </Row>
  );
}

function SecretInput({ value, onChange, configured, hint }: { value: string; onChange: (v: string) => void; configured: boolean; hint: string | null }) {
  return (
    <input
      className="text"
      type="password"
      autoComplete="off"
      spellCheck={false}
      value={value}
      placeholder={configured ? `已设置 ${hint ?? ""}（留空保持不变）` : "粘贴 API Key"}
      onChange={(e) => onChange(e.target.value)}
    />
  );
}

function TranslateSettings({ cfg, save }: { cfg: ConfigView; save: Save }) {
  const [key, setKey] = useState("");
  const [model, setModel] = useState(cfg.gemini_model);
  const dirty = key.trim() !== "" || (cfg.gemini.configured && model !== cfg.gemini_model);

  const submit = async () => {
    const patch: ConfigPatch = { gemini_model: model };
    if (key.trim()) patch.gemini_key = key;
    if (await save(patch)) setKey("");
  };

  return (
    <>
      <Row label="状态">
        <Status ok={cfg.gemini.configured} text={cfg.gemini.configured ? `已启用 · ${cfg.gemini_model}` : "未启用"} />
      </Row>
      <Row label="Gemini API Key" hint="保存在本机 config.json，不会进入代码仓库">
        <SecretInput value={key} onChange={setKey} configured={cfg.gemini.configured} hint={cfg.gemini.hint} />
      </Row>
      <Row label="模型">
        <input className="text" value={model} onChange={(e) => setModel(e.target.value)} spellCheck={false} />
      </Row>
      <div className="set-actions">
        {cfg.gemini.configured && (
          <button className="btn-text danger" onClick={() => void save({ gemini_key: "" }, "已关闭翻译")}>
            移除
          </button>
        )}
        <TestButton what="gemini" />
        <button className="btn" disabled={!dirty} onClick={() => void submit()}>
          保存
        </button>
      </div>
    </>
  );
}

function HappyPathSettings({ cfg, save }: { cfg: ConfigView; save: Save }) {
  const [url, setUrl] = useState(cfg.happypath_url);
  const [key, setKey] = useState("");
  const [marks, setMarks] = useState(marksEnabled);
  const dirty = key.trim() !== "" || (cfg.happypath.configured && url !== cfg.happypath_url);

  const submit = async () => {
    const patch: ConfigPatch = { happypath_url: url };
    if (key.trim()) patch.happypath_key = key;
    if (await save(patch)) setKey("");
  };

  return (
    <>
      <Row label="状态" hint={cfg.happypath_pending > 0 ? `${cfg.happypath_pending} 个词还没送达，连上后自动补发` : undefined}>
        <Status ok={cfg.happypath.configured} text={cfg.happypath.configured ? "已连接" : "未连接"} />
      </Row>
      <Row label="地址" hint="Happy Path 的 API 地址（含 /api/v1）。它在 Mac 上，这台电脑需要加入同一个 Tailscale 网络。">
        <input
          className="text"
          value={url}
          placeholder="https://retroword.forgotway.com/api/v1"
          onChange={(e) => setUrl(e.target.value)}
          spellCheck={false}
        />
      </Row>
      <Row label="密钥" hint="在 Happy Path「设置 → 连接插件与桌面宠物」创建，以 hp_ 开头，只显示一次">
        <SecretInput value={key} onChange={setKey} configured={cfg.happypath.configured} hint={cfg.happypath.hint} />
      </Row>
      <Row label="标出没学过的词" hint="打开英文章节时，在“没学过 / 正在学”的词下加一条浅色下划线（仅本设备）">
        <Toggle
          checked={marks}
          onChange={(v) => {
            setMarks(v);
            setMarksEnabled(v);
          }}
        />
      </Row>
      <div className="set-actions">
        {cfg.happypath.configured && (
          <button className="btn-text danger" onClick={() => void save({ happypath_key: "" }, "已断开 Happy Path")}>
            断开
          </button>
        )}
        <TestButton what="happypath" />
        <button className="btn" disabled={!dirty} onClick={() => void submit()}>
          保存
        </button>
      </div>
    </>
  );
}

function PaperSettings({ cfg, save }: { cfg: ConfigView; save: Save }) {
  const [zotero, setZotero] = useState(cfg.zotero_dir);
  const [obsidian, setObsidian] = useState(cfg.obsidian_dir);
  const dirty = zotero !== cfg.zotero_dir || obsidian !== cfg.obsidian_dir;

  const submit = () => {
    const patch: ConfigPatch = {};
    if (zotero !== cfg.zotero_dir) patch.zotero_dir = zotero;
    if (obsidian !== cfg.obsidian_dir) patch.obsidian_dir = obsidian;
    void save(patch);
  };

  return (
    <>
      <Row label="Zotero 数据目录" hint="放着 zotero.sqlite 和 storage 的文件夹；留空则用 Zotero 自己设置的那个">
        <input className="text" value={zotero} placeholder="C:\Users\你\Zotero" onChange={(e) => setZotero(e.target.value)} spellCheck={false} />
      </Row>
      <Row label="状态">
        <Status ok={cfg.zotero_ok} text={cfg.zotero_ok ? "已找到 Zotero 数据" : "没有找到 zotero.sqlite"} />
      </Row>
      <Row label="Obsidian 文件夹" hint="笔记写到 Obsidian 库里的这个文件夹；留空则不写">
        <input className="text" value={obsidian} placeholder="D:\Obsidian\论文" onChange={(e) => setObsidian(e.target.value)} spellCheck={false} />
      </Row>
      <div className="set-actions">
        <button className="btn" disabled={!dirty} onClick={submit}>
          保存
        </button>
      </div>
    </>
  );
}

function NarratorSettings({ cfg, save }: { cfg: ConfigView; save: Save }) {
  const [url, setUrl] = useState(cfg.lark_url);
  const [voice, setVoice] = useState(cfg.narrator_voice);
  const [engine, setEngine] = useState(cfg.narrator_engine);
  const [style, setStyle] = useState(cfg.narrator_style);
  const [engines, setEngines] = useState<LarkEngine[] | null>(null);
  const [enginesError, setEnginesError] = useState<string | null>(null);
  const dirty =
    url !== cfg.lark_url || voice !== cfg.narrator_voice || engine !== cfg.narrator_engine || style !== cfg.narrator_style;

  useEffect(() => {
    api.larkEngines().then(setEngines, (e: Error) => setEnginesError(e.message));
  }, [cfg.lark_url]);
  const larkDefault = engines?.find((e) => e.default);

  return (
    <>
      <Row label="服务地址" hint={<>默认 http://127.0.0.1:9233；没启动时运行 D:\Code\project\lark\start.ps1</>}>
        <input className="text" value={url} onChange={(e) => setUrl(e.target.value)} spellCheck={false} />
      </Row>
      <Row
        label="精品朗读模型"
        hint={enginesError ? `读不到 Lark 的模型列表：${enginesError}` : "换模型后已生成的音频不再复用，需要重新预生成；没加载的模型第一次用时由 Lark 自动加载"}
      >
        <select value={engine} onChange={(e) => setEngine(e.target.value)}>
          <option value="">跟随 Lark 默认{larkDefault ? `（${larkDefault.label}）` : ""}</option>
          {engines?.map((e) => (
            <option key={e.id} value={e.id}>
              {e.label}
              {e.loaded ? "" : "（未加载）"}
            </option>
          ))}
          {engine && !engines?.some((e) => e.id === engine) && <option value={engine}>{engine}</option>}
        </select>
      </Row>
      <Row label="精品朗读声音" hint="Lark 的 voices 文件夹里的声音名">
        <input className="text" value={voice} onChange={(e) => setVoice(e.target.value)} spellCheck={false} />
      </Row>
      <Row label="朗读风格" hint="给模型的语气指令（只有 CosyVoice 会照做）；改了以后已生成的音频不再复用">
        <textarea className="text" rows={2} value={style} onChange={(e) => setStyle(e.target.value)} />
      </Row>
      <div className="set-actions">
        <TestButton what="lark" />
        <button className="btn" disabled={!dirty} onClick={() => void save({ lark_url: url, narrator_voice: voice, narrator_engine: engine, narrator_style: style })}>
          保存
        </button>
      </div>
      <p className="muted small">整本预生成在播放页的“声音与语速”面板里按书开启。</p>
    </>
  );
}

function NetworkSettings({ cfg, save }: { cfg: ConfigView; save: Save }) {
  const [port, setPort] = useState(String(cfg.port));
  const portNum = Number(port);
  const portValid = Number.isInteger(portNum) && portNum >= 1024 && portNum <= 65535;

  return (
    <>
      <Row label="允许局域网访问" hint="同一网络里的任何设备都能打开，没有密码保护。只在家里等可信网络使用。">
        <Toggle checked={cfg.lan} onChange={(v) => void save({ lan: v }, v ? "已开启，重启后生效" : "已关闭，重启后生效")} />
      </Row>
      <Row label="端口">
        <div className="inline">
          <input className="text short" value={port} inputMode="numeric" onChange={(e) => setPort(e.target.value)} />
          <button className="btn" disabled={!portValid || portNum === cfg.port} onClick={() => void save({ port: portNum })}>
            保存
          </button>
        </div>
      </Row>
      {cfg.lan_urls.length > 0 && (
        <Row label="手机访问地址">
          {cfg.lan_urls.map((u) => (
            <code key={u} className="code">
              {u}
            </code>
          ))}
        </Row>
      )}
    </>
  );
}

function StorageSettings({ cfg, onChanged, onToast }: { cfg: ConfigView; onChanged: () => void; onToast: (m: string) => void }) {
  const [busy, setBusy] = useState(false);

  const clearAudio = async () => {
    if (!window.confirm("删除缓存的朗读音频？已排队预生成的精品朗读会保留，其余的会在播放时重新生成。")) return;
    setBusy(true);
    try {
      const r = await api.clearAudio();
      onToast(`已删除 ${r.files} 个文件，释放 ${bytes(r.bytes)}${r.kept ? `，保留精品朗读 ${r.kept} 句` : ""}`);
      onChanged();
    } catch (e) {
      onToast((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const copy = (text: string) => {
    navigator.clipboard.writeText(text).then(
      () => onToast("已复制路径"),
      () => onToast("复制失败"),
    );
  };

  return (
    <>
      <Row label="朗读音频" hint={`${cfg.audio.files} 个片段 · ${bytes(cfg.audio.bytes)}`}>
        <button className="btn-text" disabled={busy || cfg.audio.files === 0} onClick={() => void clearAudio()}>
          清理
        </button>
      </Row>
      <Row label="翻译缓存" hint={`${cfg.translations} 条`}>
        <span className="muted small">随数据库保存</span>
      </Row>
      {[
        { label: "配置文件", path: cfg.config_path },
        { label: "数据库与笔记", path: cfg.data_dir },
        { label: "缓存", path: cfg.cache_dir },
      ].map((p) => (
        <Row key={p.label} label={p.label}>
          <div className="inline">
            <code className="code grow">{p.path}</code>
            <button className="btn-text" onClick={() => copy(p.path)}>
              复制
            </button>
          </div>
        </Row>
      ))}
    </>
  );
}

function About({ cfg }: { cfg: ConfigView }) {
  return (
    <>
      <Row label="版本">
        <span>Auris {cfg.version}</span>
      </Row>
      <Row label="快捷键">
        <ul className="keys small">
          <li>
            <kbd>空格</kbd> 播放 / 暂停
          </li>
          <li>
            <kbd>←</kbd> <kbd>→</kbd> 上一句 / 下一句
          </li>
          <li>
            <kbd>PageUp</kbd> <kbd>PageDown</kbd> 上一章 / 下一章
          </li>
          <li>
            <kbd>Esc</kbd> 关闭菜单和翻译卡片
          </li>
        </ul>
      </Row>
    </>
  );
}
