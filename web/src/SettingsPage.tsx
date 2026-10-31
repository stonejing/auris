import { type ReactNode, useEffect, useRef, useState } from "react";
import { api, type ConfigPatch, type ConfigView, type Lang, type SettingsView, type TestResult } from "./api";
import { Icon } from "./icons";

const SECTIONS = [
  { id: "voice", label: "朗读与声音" },
  { id: "library", label: "书库" },
  { id: "translate", label: "翻译" },
  { id: "azure", label: "Azure 语音" },
  { id: "narrator", label: "精品朗读" },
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

  useEffect(() => {
    api.config().then(setCfg, (e: Error) => setError(e.message));
  }, []);

  useEffect(() => {
    if (!toast) return;
    const id = window.setTimeout(() => setToast(null), 2200);
    return () => window.clearTimeout(id);
  }, [toast]);

  // Highlight the section being read in the left nav.
  useEffect(() => {
    const root = mainRef.current;
    if (!root || !cfg) return;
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
        {SECTIONS.map((s) => (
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

        <Section id="voice" title="朗读与声音" desc="每句话按它的语言选声音。改动立即生效。">
          {settings ? (
            <VoiceSettings settings={settings} onChange={onSettingsChange} onBeforePreview={onBeforePreview} onError={setToast} />
          ) : (
            <p className="muted small">加载中…</p>
          )}
        </Section>

        {cfg && (
          <>
            <Section id="library" title="书库" desc="Auris 只读取 Calibre 书库，从不修改它。">
              <LibrarySettings cfg={cfg} save={save} onToast={setToast} />
            </Section>
            <Section id="translate" title="翻译" desc="划词翻译用 Gemini。结果缓存在本地，同一段只请求一次。保存后立即生效。">
              <TranslateSettings cfg={cfg} save={save} />
            </Section>
            <Section id="azure" title="Azure 语音" desc="可选。微软官方的神经语音接口，按量计费，有免费额度。重启后生效。">
              <AzureSettings cfg={cfg} save={save} />
            </Section>
            <Section id="narrator" title="精品朗读（CosyVoice）" desc="本地 CosyVoice 服务在后台为整本书预先生成更自然的朗读。重启后生效。">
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

function TestButton({ what }: { what: "gemini" | "azure" | "cosyvoice" }) {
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
      <Row label="语速" hint={`${settings.settings.rate.toFixed(1)}×`}>
        <input
          type="range"
          min={0.5}
          max={3}
          step={0.1}
          value={settings.settings.rate}
          onChange={(e) => onChange({ rate: Number(e.target.value) })}
        />
      </Row>
      <Row label="优先播放精品朗读" hint="已用 CosyVoice 生成的句子用它播放，其余用上面的声音">
        <Toggle checked={settings.settings.narrated} onChange={(v) => onChange({ narrated: v })} />
      </Row>
    </>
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

function LibrarySettings({ cfg, save, onToast }: { cfg: ConfigView; save: Save; onToast: (m: string) => void }) {
  const [library, setLibrary] = useState(cfg.library);
  const [calibre, setCalibre] = useState(cfg.calibre_dir ?? "");
  const [scanning, setScanning] = useState(false);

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
      <Row
        label="Calibre 书库"
        hint={
          cfg.library_ok ? (
            <Status ok text={`${cfg.books} 本书，其中 ${cfg.importable} 本可以听`} />
          ) : (
            <Status ok={false} text="找不到 metadata.db" />
          )
        }
      >
        <div className="inline">
          <input className="text" value={library} onChange={(e) => setLibrary(e.target.value)} spellCheck={false} />
          <button className="btn" disabled={library === cfg.library} onClick={() => void save({ library })}>
            保存
          </button>
        </div>
        <button className="btn-text small-btn" onClick={() => void save({ library: "" }, "已改回 Calibre 当前使用的书库")}>
          使用 Calibre 当前的书库
        </button>
      </Row>
      <Row label="ebook-convert 位置" hint="Calibre 安装目录，用来把 MOBI / AZW3 转成 EPUB">
        <div className="inline">
          <input
            className="text"
            value={calibre}
            placeholder="自动查找"
            onChange={(e) => setCalibre(e.target.value)}
            spellCheck={false}
          />
          <button className="btn" disabled={calibre === (cfg.calibre_dir ?? "")} onClick={() => void save({ calibre_dir: calibre })}>
            保存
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

function AzureSettings({ cfg, save }: { cfg: ConfigView; save: Save }) {
  const [key, setKey] = useState("");
  const [region, setRegion] = useState(cfg.azure_region);
  const dirty = key.trim() !== "" || (cfg.azure.configured && region !== cfg.azure_region);

  const submit = async () => {
    const patch: ConfigPatch = { azure_region: region };
    if (key.trim()) patch.azure_key = key;
    if (await save(patch)) setKey("");
  };

  return (
    <>
      <Row label="状态">
        <Status ok={cfg.azure.configured} text={cfg.azure.configured ? `已配置 · ${cfg.azure_region}` : "未配置"} />
      </Row>
      <Row label="密钥">
        <SecretInput value={key} onChange={setKey} configured={cfg.azure.configured} hint={cfg.azure.hint} />
      </Row>
      <Row label="区域" hint="Azure 资源所在区域，例如 eastasia、japaneast">
        <input className="text" value={region} placeholder="eastasia" onChange={(e) => setRegion(e.target.value)} spellCheck={false} />
      </Row>
      <div className="set-actions">
        {cfg.azure.configured && (
          <button className="btn-text danger" onClick={() => void save({ azure_key: "" }, "已移除 Azure")}>
            移除
          </button>
        )}
        <TestButton what="azure" />
        <button className="btn" disabled={!dirty} onClick={() => void submit()}>
          保存
        </button>
      </div>
    </>
  );
}

function NarratorSettings({ cfg, save }: { cfg: ConfigView; save: Save }) {
  const [url, setUrl] = useState(cfg.cosy_url);
  const [voice, setVoice] = useState(cfg.cosy_voice);
  const [style, setStyle] = useState(cfg.cosy_style);
  const dirty = url !== cfg.cosy_url || voice !== cfg.cosy_voice || style !== cfg.cosy_style;

  return (
    <>
      <Row label="服务地址">
        <input className="text" value={url} onChange={(e) => setUrl(e.target.value)} spellCheck={false} />
      </Row>
      <Row label="声音" hint="服务 voices 文件夹里的声音名">
        <input className="text" value={voice} onChange={(e) => setVoice(e.target.value)} spellCheck={false} />
      </Row>
      <Row label="朗读风格" hint="给模型的语气指令；改了以后已生成的音频不再复用">
        <textarea className="text" rows={2} value={style} onChange={(e) => setStyle(e.target.value)} />
      </Row>
      <div className="set-actions">
        <TestButton what="cosyvoice" />
        <button className="btn" disabled={!dirty} onClick={() => void save({ cosy_url: url, cosy_voice: voice, cosy_style: style })}>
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

  const clear = async (what: "audio" | "converted") => {
    const msg =
      what === "audio"
        ? "删除缓存的朗读音频？已排队预生成的精品朗读会保留，其余的会在播放时重新生成。"
        : "删除转换出来的 EPUB？下次打开这些书时会重新转换。";
    if (!window.confirm(msg)) return;
    setBusy(true);
    try {
      const r = what === "audio" ? await api.clearAudio() : await api.clearConverted();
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
        <button className="btn-text" disabled={busy || cfg.audio.files === 0} onClick={() => void clear("audio")}>
          清理
        </button>
      </Row>
      <Row label="转换的 EPUB" hint={`${cfg.converted.files} 本 · ${bytes(cfg.converted.bytes)}`}>
        <button className="btn-text" disabled={busy || cfg.converted.files === 0} onClick={() => void clear("converted")}>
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
