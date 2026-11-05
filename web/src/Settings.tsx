import { useEffect, useState } from "react";
import { api, caps, type Lang, type Pregen, type SettingsView } from "./api";
import { Icon } from "./icons";

const LANG_LABEL: Record<Lang, string> = { zh: "中文", en: "English", ja: "日本語" };

export function SettingsPanel({
  settings,
  bookKey,
  bookRate,
  onBookRateChange,
  onChange,
  onClose,
  cloudWanted,
}: {
  settings: SettingsView;
  /** The open book, for its whole-book narration. */
  bookKey?: string;
  /** Desktop, logged in to the cloud: whether the book was put on the cloud shelf by hand. */
  cloudWanted?: boolean;
  /** The open book's own rate; null follows the default. */
  bookRate: number | null;
  onBookRateChange: (rate: number | null) => void;
  onChange: (patch: Partial<SettingsView["settings"]>) => void;
  onClose: () => void;
}) {
  const key = (l: Lang) => `voice_${l}` as const;
  const rate = bookRate ?? settings.settings.rate;
  return (
    <div className="panel" role="dialog" aria-label="声音与语速">
      <div className="panel-head">
        <strong>声音与语速</strong>
        <button className="icon-btn" onClick={onClose} aria-label="关闭">
          <Icon name="close" />
        </button>
      </div>
      {(["zh", "en", "ja"] as Lang[]).map((l) => {
        const voices = settings.voices.filter((v) => v.lang === l);
        if (voices.length === 0) return null;
        return (
          <label key={l} className="field">
            <span>{LANG_LABEL[l]}</span>
            <select
              value={settings.settings[key(l)] ?? settings.defaults[l]}
              onChange={(e) => onChange({ [key(l)]: e.target.value })}
            >
              {voices.map((v) => (
                <option key={v.id} value={v.id}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
        );
      })}
      <label className="field">
        <span>
          本书语速 {rate.toFixed(1)}×
          {bookRate === null ? <span className="muted small">（跟随默认）</span> : null}
        </span>
        <input type="range" min={0.5} max={3} step={0.1} value={rate} onChange={(e) => onBookRateChange(Number(e.target.value))} />
      </label>
      {bookRate !== null && (
        <button className="btn-text" onClick={() => onBookRateChange(null)}>
          恢复默认语速（{settings.settings.rate.toFixed(1)}×）
        </button>
      )}
      {caps.desktop ? (
        <>
          <p className="muted small">每句话按其语言自动选择声音。Edge 语音需要联网，能逐词高亮；「Lark ·」开头的声音由本机的 Lark 用显卡现场合成，Lark 要在运行，只高亮整句，MOSS-Nano 最快。</p>
          <label className="check">
            <input type="checkbox" checked={settings.settings.narrated} onChange={(e) => onChange({ narrated: e.target.checked })} />
            <span>优先播放精品朗读（Lark 预生成的音频）</span>
          </label>
          {bookKey !== undefined && <Narration bookKey={bookKey} />}
          {bookKey !== undefined && cloudWanted !== undefined && <CloudShelf bookKey={bookKey} wanted={cloudWanted} />}
        </>
      ) : (
        <p className="muted small">每句话按其语言自动选择声音，由 Auris Cloud 用 Edge 语音合成，能逐词高亮。声音设置在所有设备间同步。</p>
      )}
    </div>
  );
}

/** Desktop, logged in to the cloud: keep this book on the cloud shelf. */
function CloudShelf({ bookKey, wanted }: { bookKey: string; wanted: boolean }) {
  const [on, setOn] = useState(wanted);
  const change = (v: boolean) => {
    setOn(v);
    api.setCloudShelf(bookKey, v).catch(() => setOn(!v));
  };
  return (
    <label className="check">
      <input type="checkbox" checked={on} onChange={(e) => change(e.target.checked)} />
      <span>放到云端书架（听过的书会自动放上去）</span>
    </label>
  );
}

export function duration(secs: number): string {
  const h = Math.floor(secs / 3600);
  const m = Math.round((secs % 3600) / 60);
  return h > 0 ? `约 ${h} 小时 ${m} 分` : `约 ${Math.max(m, 1)} 分钟`;
}

/** Queue state and progress of this book's narration; polls while open. */
function Narration({ bookKey }: { bookKey: string }) {
  const [state, setState] = useState<Pregen | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    const load = () => api.pregen(bookKey).then((p) => alive && setState(p), (e: Error) => alive && setError(e.message));
    void load();
    const timer = window.setInterval(load, 5000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [bookKey]);

  const toggle = async () => {
    if (!state) return;
    setBusy(true);
    setError(null);
    try {
      setState(await (state.queued ? api.stopPregen(bookKey) : api.startPregen(bookKey)));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  if (!state) return error ? <p className="err small">{error}</p> : null;
  const pct = state.total > 0 ? (state.done / state.total) * 100 : 0;
  const complete = state.total > 0 && state.done >= state.total;
  let status: string;
  if (complete) status = "整本已生成";
  else if (!state.queued) status = state.done > 0 ? "已暂停" : "未生成";
  else if (state.online === false) status = "Lark 语音服务未运行，启动后自动继续";
  else if (state.done_at) status = `已完成，${state.total - state.done} 句未能生成（用快速语音）`;
  else if (state.active) status = state.eta_secs != null ? `生成中，剩余${duration(state.eta_secs)}` : "生成中";
  else status = "排队中";

  return (
    <div className="narration">
      <div className="narration-head">
        <strong>精品朗读</strong>
        <span className="muted small">
          {state.voice.replace(/^cosy:/, "")}
          {state.engine && ` · ${state.engine}`}
        </span>
      </div>
      <div className="progress" title={`${state.done} / ${state.total} 句`}>
        <div style={{ width: `${pct}%` }} />
      </div>
      <div className="narration-row">
        <span className="small">
          {state.total > 0 ? `${state.done} / ${state.total} 句 · ` : ""}
          {status}
        </span>
        {!complete && (
          <button className="btn-text" disabled={busy} onClick={() => void toggle()}>
            {state.queued ? "暂停" : state.done > 0 ? "继续生成" : "整本预生成"}
          </button>
        )}
      </div>
      {state.online === false && state.error && <p className="muted small">{state.error}</p>}
      {error && <p className="err small">{error}</p>}
      <p className="muted small">在后台用本地显卡逐句生成，从当前位置往后开始；已生成的句子播放时自动替换为精品朗读。</p>
    </div>
  );
}
