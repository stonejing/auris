import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api, type BookDetail, type ChapterView, type Lang, type SettingsView } from "./api";
import { Engine } from "./engine";
import { Cover } from "./Library";
import { Icon } from "./icons";

export function Player({ bookId, onBack }: { bookId: number; onBack: () => void }) {
  const [book, setBook] = useState<BookDetail | null>(null);
  const [settings, setSettings] = useState<SettingsView | null>(null);
  const [engine, setEngine] = useState<Engine | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    let created: Engine | null = null;
    Promise.all([api.book(bookId), api.settings(), api.outline(bookId)]).then(
      ([b, s, outline]) => {
        if (cancelled) return;
        setBook(b);
        setSettings(s);
        created = new Engine(bookId, outline, b.progress?.seq ?? 0, s.settings.rate);
        setEngine(created);
      },
      (e: Error) => !cancelled && setError(e.message),
    );
    return () => {
      cancelled = true;
      created?.destroy();
    };
  }, [bookId]);

  if (error) {
    return (
      <div className="center-note">
        <p>无法打开：{error}</p>
        <button className="btn" onClick={onBack}>
          返回书库
        </button>
      </div>
    );
  }
  if (!engine || !book || !settings) {
    return <div className="center-note">正在解析这本书…（首次打开需要几秒）</div>;
  }
  return <PlayerView engine={engine} book={book} settings={settings} setSettings={setSettings} onBack={onBack} />;
}

function PlayerView({
  engine,
  book,
  settings,
  setSettings,
  onBack,
}: {
  engine: Engine;
  book: BookDetail;
  settings: SettingsView;
  setSettings: (s: SettingsView) => void;
  onBack: () => void;
}) {
  const state = useSyncExternalStore(engine.subscribe, engine.getState);
  const chIdx = engine.chapterIndexOf(state.seq);
  const chInfo = engine.chapterInfo(chIdx);
  const [chapter, setChapter] = useState<ChapterView | null>(null);
  const [follow, setFollow] = useState(true);
  const [tocOpen, setTocOpen] = useState(() => window.innerWidth > 900);
  const [panel, setPanel] = useState(false);
  const readerRef = useRef<HTMLDivElement>(null);
  const tocRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let live = true;
    engine.loadChapter(chIdx).then((c) => live && setChapter(c));
    return () => {
      live = false;
    };
  }, [engine, chIdx]);

  // Keep the current sentence in view unless the reader scrolled away.
  useEffect(() => {
    if (!follow || chapter?.idx !== chIdx) return;
    const el = readerRef.current?.querySelector(`[data-seq="${state.seq}"]`);
    el?.scrollIntoView({ block: "center", behavior: "smooth" });
  }, [state.seq, chapter, chIdx, follow]);

  useEffect(() => {
    tocRef.current?.querySelector(".toc-item.on")?.scrollIntoView({ block: "center" });
  }, [chIdx, tocOpen]);

  // Keyboard: space play/pause, ←/→ sentence, PageUp/PageDown chapter.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) return;
      if (e.code === "Space") {
        e.preventDefault();
        engine.toggle();
      } else if (e.key === "ArrowRight") void engine.advance(1);
      else if (e.key === "ArrowLeft") void engine.advance(-1);
      else if (e.key === "PageDown") engine.jumpChapter(1);
      else if (e.key === "PageUp") engine.jumpChapter(-1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [engine]);

  // Media keys and the OS "now playing" card.
  useEffect(() => {
    if (!("mediaSession" in navigator)) return;
    const ms = navigator.mediaSession;
    ms.metadata = new MediaMetadata({
      title: chInfo?.title ?? book.title,
      artist: book.authors.join("、"),
      album: book.title,
      artwork: book.has_cover ? [{ src: api.coverUrl(book.id), type: "image/jpeg" }] : [],
    });
    ms.playbackState = state.playing ? "playing" : "paused";
  }, [book, chInfo?.title, state.playing]);

  useEffect(() => {
    if (!("mediaSession" in navigator)) return;
    const ms = navigator.mediaSession;
    ms.setActionHandler("play", () => void engine.play());
    ms.setActionHandler("pause", () => engine.pause());
    ms.setActionHandler("nexttrack", () => void engine.advance(1));
    ms.setActionHandler("previoustrack", () => void engine.advance(-1));
    return () => {
      for (const a of ["play", "pause", "nexttrack", "previoustrack"] as const) ms.setActionHandler(a, null);
    };
  }, [engine]);

  const saveSettings = useCallback(
    (patch: Partial<SettingsView["settings"]>) => {
      const next = { ...settings, settings: { ...settings.settings, ...patch } };
      setSettings(next);
      api.saveSettings(next.settings).catch(() => undefined);
      if (patch.rate !== undefined) engine.setRate(patch.rate);
      else engine.resetVoices();
    },
    [settings, setSettings, engine],
  );

  const changeRate = (delta: number) => {
    const rate = Math.round(Math.min(3, Math.max(0.5, state.rate + delta)) * 10) / 10;
    saveSettings({ rate });
  };

  const total = engine.outline.total;
  const pct = total > 0 ? ((state.seq + 1) / total) * 100 : 0;

  return (
    <div className={tocOpen ? "player toc-open" : "player"}>
      <header className="player-top">
        <button className="icon-btn" onClick={onBack} title="返回书库" aria-label="返回书库">
          <Icon name="back" />
        </button>
        <button className="icon-btn" onClick={() => setTocOpen(!tocOpen)} title="目录" aria-label="目录">
          <Icon name="list" />
        </button>
        <div className="top-title">
          <div className="book-title">{book.title}</div>
          <div className="muted small">{chInfo?.title}</div>
        </div>
        <button className="icon-btn" onClick={() => setPanel(!panel)} title="声音与语速" aria-label="设置">
          <Icon name="tune" />
        </button>
      </header>

      <aside className="toc" ref={tocRef} aria-label="目录">
        {engine.outline.chapters.map((c) => (
          <button
            key={c.idx}
            className={c.idx === chIdx ? "toc-item on" : "toc-item"}
            onClick={() => {
              setFollow(true);
              void engine.seek(c.first_seq);
              if (window.innerWidth <= 900) setTocOpen(false);
            }}
          >
            {c.title}
          </button>
        ))}
      </aside>

      <main
        className="reader"
        ref={readerRef}
        onWheel={() => setFollow(false)}
        onTouchMove={() => setFollow(false)}
      >
        <article className="page">
          {chapter?.idx === chIdx ? (
            chapter.paras.map((p, i) => {
              const content = p.sentences.map((s) => (
                <span key={s.seq}>
                  <span
                    data-seq={s.seq}
                    className={`s${s.seq === state.seq ? " on" : ""}${s.speak ? "" : " mute"}`}
                    onClick={() => {
                      setFollow(true);
                      void engine.play(s.seq);
                    }}
                  >
                    {s.text}
                  </span>
                  {s.br ? <br /> : s.lang === "en" ? " " : null}
                </span>
              ));
              return p.kind === "heading" ? <h2 key={i}>{content}</h2> : <p key={i}>{content}</p>;
            })
          ) : (
            <div className="center-note">加载中…</div>
          )}
        </article>
      </main>

      {!follow && (
        <button className="follow-btn" onClick={() => setFollow(true)}>
          <Icon name="target" /> 回到当前句
        </button>
      )}

      {panel && <SettingsPanel settings={settings} onChange={saveSettings} onClose={() => setPanel(false)} />}

      <footer className="controls">
        <div className="progress" title={`${Math.round(pct)}%`}>
          <div style={{ width: `${pct}%` }} />
        </div>
        <div className="controls-row">
          <div className="now">
            <Cover book={book} size="small" />
            <div className="now-text">
              <div className="small">{chInfo?.title}</div>
              <div className="muted small">
                {state.error ? <span className="err">{state.error}</span> : `${Math.round(pct)}% · ${state.seq + 1}/${total}`}
              </div>
            </div>
          </div>
          <div className="transport">
            <button className="icon-btn" onClick={() => engine.jumpChapter(-1)} title="上一章 (PageUp)" aria-label="上一章">
              <Icon name="skip-back" />
            </button>
            <button className="icon-btn" onClick={() => void engine.advance(-1)} title="上一句 (←)" aria-label="上一句">
              <Icon name="prev" />
            </button>
            <button className="play-btn" onClick={() => engine.toggle()} title="播放/暂停 (空格)" aria-label="播放/暂停">
              {state.loading ? <span className="spinner" /> : <Icon name={state.playing ? "pause" : "play"} />}
            </button>
            <button className="icon-btn" onClick={() => void engine.advance(1)} title="下一句 (→)" aria-label="下一句">
              <Icon name="next" />
            </button>
            <button className="icon-btn" onClick={() => engine.jumpChapter(1)} title="下一章 (PageDown)" aria-label="下一章">
              <Icon name="skip-forward" />
            </button>
          </div>
          <div className="rate">
            <button className="icon-btn small" onClick={() => changeRate(-0.1)} aria-label="减速">
              −
            </button>
            <span className="rate-value">{state.rate.toFixed(1)}×</span>
            <button className="icon-btn small" onClick={() => changeRate(0.1)} aria-label="加速">
              +
            </button>
          </div>
        </div>
      </footer>
    </div>
  );
}

const LANG_LABEL: Record<Lang, string> = { zh: "中文", en: "English", ja: "日本語" };

function SettingsPanel({
  settings,
  onChange,
  onClose,
}: {
  settings: SettingsView;
  onChange: (patch: Partial<SettingsView["settings"]>) => void;
  onClose: () => void;
}) {
  const key = (l: Lang) => `voice_${l}` as const;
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
        <span>语速 {settings.settings.rate.toFixed(1)}×</span>
        <input
          type="range"
          min={0.5}
          max={3}
          step={0.1}
          value={settings.settings.rate}
          onChange={(e) => onChange({ rate: Number(e.target.value) })}
        />
      </label>
      <p className="muted small">每句话按其语言自动选择声音。配置 Azure 密钥后可使用更自然的神经语音。</p>
    </div>
  );
}
