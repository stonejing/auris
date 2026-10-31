import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { api, type BookDetail, type ChapterView, type Note, type SettingsView, type Translation } from "./api";
import { Engine, type Sleep } from "./engine";
import { Cover } from "./Library";
import { Icon } from "./icons";
import { SettingsPanel } from "./Settings";

/** The action menu for a clicked sentence or a text selection. */
interface Popup {
  kind: "sentence" | "selection";
  seq: number;
  text: string;
  x: number;
  top: number;
  bottom: number;
}

interface Editing {
  seq: number;
  quote: string;
  note?: Note;
  /** Prefilled text for a new note (e.g. a translation). */
  draft?: string;
}

interface Translating {
  popup: Popup;
  result: Translation | null;
  error: string | null;
}

export function Player({
  engine,
  book,
  settings,
  onSettingsChange,
  onBack,
}: {
  engine: Engine;
  book: BookDetail;
  settings: SettingsView;
  onSettingsChange: (patch: Partial<SettingsView["settings"]>) => void;
  onBack: () => void;
}) {
  const state = useSyncExternalStore(engine.subscribe, engine.getState);
  /** Chapter being played. */
  const chIdx = engine.chapterIndexOf(state.seq);
  /** Chapter being read when browsing away from playback; null follows playback. */
  const [viewIdx, setViewIdx] = useState<number | null>(null);
  const shownIdx = viewIdx ?? chIdx;
  const chInfo = engine.chapterInfo(chIdx);
  const [chapter, setChapter] = useState<ChapterView | null>(null);
  const [follow, setFollow] = useState(true);
  const [tocOpen, setTocOpen] = useState(() => window.innerWidth > 900);
  const [side, setSide] = useState<"toc" | "notes">("toc");
  const [panel, setPanel] = useState(false);
  const [notes, setNotes] = useState<Note[]>([]);
  const [popup, setPopup] = useState<Popup | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [translating, setTranslating] = useState<Translating | null>(null);
  const [scrollTarget, setScrollTarget] = useState<number | null>(null);
  const readerRef = useRef<HTMLDivElement>(null);
  const tocRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    api.notes(book.id).then(setNotes, () => undefined);
  }, [book.id]);

  const notesBySeq = useMemo(() => {
    const m = new Map<number, Note[]>();
    for (const n of notes) m.set(n.seq, [...(m.get(n.seq) ?? []), n]);
    return m;
  }, [notes]);

  useEffect(() => {
    let live = true;
    engine.loadChapter(shownIdx).then((c) => live && setChapter(c));
    setPopup(null);
    return () => {
      live = false;
    };
  }, [engine, shownIdx]);

  // Playback caught up with the chapter being browsed.
  useEffect(() => {
    if (viewIdx === chIdx) setViewIdx(null);
  }, [viewIdx, chIdx]);

  // Keep the current sentence in view unless the reader scrolled or browsed away.
  useEffect(() => {
    if (!follow || viewIdx !== null || chapter?.idx !== chIdx) return;
    readerRef.current?.querySelector(`[data-seq="${state.seq}"]`)?.scrollIntoView({ block: "center", behavior: "smooth" });
  }, [state.seq, chapter, chIdx, follow, viewIdx]);

  // Jump to a note's sentence once its chapter is on screen.
  useEffect(() => {
    if (scrollTarget === null || chapter?.idx !== engine.chapterIndexOf(scrollTarget)) return;
    const el = readerRef.current?.querySelector(`[data-seq="${scrollTarget}"]`);
    setScrollTarget(null);
    if (!el) return;
    el.scrollIntoView({ block: "center" });
    el.classList.add("flash");
    window.setTimeout(() => el.classList.remove("flash"), 1600);
  }, [scrollTarget, chapter, engine]);

  useEffect(() => {
    tocRef.current?.querySelector(".toc-item.on")?.scrollIntoView({ block: "center" });
  }, [shownIdx, tocOpen, side]);

  useEffect(() => {
    if (!toast) return;
    const id = window.setTimeout(() => setToast(null), 1800);
    return () => window.clearTimeout(id);
  }, [toast]);

  useEffect(() => {
    if (!popup && !translating) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      setPopup(null);
      setTranslating(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [popup, translating]);

  const backToCurrent = () => {
    setViewIdx(null);
    setFollow(true);
  };

  const closeTocOnPhone = () => {
    if (window.innerWidth <= 900) setTocOpen(false);
  };

  /** While playing, the TOC only browses; while paused it also moves the listening position. */
  const openChapter = (idx: number, firstSeq: number) => {
    if (state.playing) {
      setViewIdx(idx === chIdx ? null : idx);
      setFollow(false);
      readerRef.current?.scrollTo({ top: 0 });
    } else {
      setViewIdx(null);
      setFollow(true);
      void engine.seek(firstSeq);
    }
    closeTocOnPhone();
  };

  const goToNote = (n: Note) => {
    const idx = engine.chapterIndexOf(n.seq);
    setViewIdx(idx === chIdx ? null : idx);
    setFollow(false);
    setScrollTarget(n.seq);
    closeTocOnPhone();
  };

  // A tap on a sentence or a finished text selection opens the action menu; nothing plays by itself.
  const onPointerUp = (e: React.PointerEvent) => {
    const { clientX, clientY } = e;
    const target = e.target as Element;
    window.setTimeout(() => {
      const sel = window.getSelection();
      const text = sel && !sel.isCollapsed ? sel.toString().trim() : "";
      if (sel && text) {
        const range = sel.getRangeAt(0);
        const node = range.startContainer;
        const el = (node instanceof Element ? node : node.parentElement)?.closest<HTMLElement>("[data-seq]");
        if (!el) return;
        const r = range.getBoundingClientRect();
        setPopup({ kind: "selection", seq: Number(el.dataset.seq), text, x: r.left + r.width / 2, top: r.top, bottom: r.bottom });
        return;
      }
      const el = target.closest<HTMLElement>("[data-seq]");
      if (!el) return setPopup(null);
      const seq = Number(el.dataset.seq);
      setPopup((cur) =>
        cur?.kind === "sentence" && cur.seq === seq
          ? null
          : { kind: "sentence", seq, text: el.textContent ?? "", x: clientX, top: clientY - 14, bottom: clientY + 14 },
      );
    }, 0);
  };

  const playFrom = (seq: number) => {
    setPopup(null);
    window.getSelection()?.removeAllRanges();
    backToCurrent();
    void engine.play(seq);
  };

  const translate = (p: Popup) => {
    setPopup(null);
    // The paragraph around the text lets the model pick the right sense.
    const el = readerRef.current?.querySelector(`[data-seq="${p.seq}"]`);
    const context = el?.closest("p, h2")?.textContent ?? "";
    setTranslating({ popup: p, result: null, error: null });
    api.translate({ text: p.text, context, book: book.id, seq: p.seq }).then(
      (result) => setTranslating((t) => (t?.popup === p ? { ...t, result } : t)),
      (e: Error) => setTranslating((t) => (t?.popup === p ? { ...t, error: e.message } : t)),
    );
  };

  const copy = async (text: string) => {
    setPopup(null);
    try {
      await navigator.clipboard.writeText(text);
      setToast("已复制");
    } catch {
      setToast("复制失败");
    }
  };

  const saveNote = async (text: string) => {
    if (!editing) return;
    try {
      if (editing.note) {
        const id = editing.note.id;
        await api.updateNote(id, text);
        setNotes((ns) => ns.map((n) => (n.id === id ? { ...n, note: text } : n)));
      } else {
        const created = await api.addNote(book.id, { seq: editing.seq, quote: editing.quote, note: text });
        setNotes((ns) => [...ns, created].sort((a, b) => a.seq - b.seq || a.id - b.id));
      }
      setEditing(null);
      window.getSelection()?.removeAllRanges();
      setToast("笔记已保存");
    } catch (e) {
      setToast(e instanceof Error ? e.message : "保存失败");
    }
  };

  const deleteNote = async (n: Note) => {
    try {
      await api.deleteNote(n.id);
      setNotes((ns) => ns.filter((x) => x.id !== n.id));
      setEditing(null);
    } catch (e) {
      setToast(e instanceof Error ? e.message : "删除失败");
    }
  };

  const changeRate = (delta: number) => {
    const rate = Math.round(Math.min(3, Math.max(0.5, state.rate + delta)) * 10) / 10;
    onSettingsChange({ rate });
  };

  const total = engine.outline.total;
  const pct = total > 0 ? ((state.seq + 1) / total) * 100 : 0;
  const away = !follow || viewIdx !== null;

  return (
    <div className={tocOpen ? "player toc-open" : "player"}>
      <header className="player-top">
        <button className="icon-btn" onClick={onBack} title="返回书库（继续播放）" aria-label="返回书库">
          <Icon name="back" />
        </button>
        <button className="icon-btn" onClick={() => setTocOpen(!tocOpen)} title="目录与笔记" aria-label="目录与笔记">
          <Icon name="list" />
        </button>
        <div className="top-title">
          <div className="book-title">{book.title}</div>
          <div className="muted small">{engine.chapterInfo(shownIdx)?.title}</div>
        </div>
        <button className="icon-btn" onClick={() => setPanel(!panel)} title="声音与语速" aria-label="设置">
          <Icon name="tune" />
        </button>
      </header>

      <aside className="toc" aria-label="目录与笔记">
        <div className="side-tabs" role="tablist">
          <button role="tab" aria-selected={side === "toc"} className={side === "toc" ? "on" : ""} onClick={() => setSide("toc")}>
            目录
          </button>
          <button
            role="tab"
            aria-selected={side === "notes"}
            className={side === "notes" ? "on" : ""}
            onClick={() => setSide("notes")}
          >
            笔记{notes.length > 0 && <span className="side-count"> {notes.length}</span>}
          </button>
        </div>
        <div className="toc-scroll" ref={tocRef}>
          {side === "toc" ? (
            engine.outline.chapters.map((c) => (
              <button
                key={c.idx}
                className={`toc-item${c.idx === shownIdx ? " on" : ""}${c.idx === chIdx ? " playing" : ""}`}
                onClick={() => openChapter(c.idx, c.first_seq)}
              >
                {c.title}
              </button>
            ))
          ) : notes.length === 0 ? (
            <p className="muted small side-empty">点击句子或选中文字，选“记笔记”。</p>
          ) : (
            notes.map((n) => (
              <div key={n.id} className="note-item">
                <button className="note-quote" onClick={() => goToNote(n)} title="跳到原文">
                  {n.quote}
                </button>
                {n.note && <div className="note-text">{n.note}</div>}
                <div className="note-meta muted small">
                  <span>{engine.chapterInfo(engine.chapterIndexOf(n.seq))?.title}</span>
                  <button onClick={() => setEditing({ seq: n.seq, quote: n.quote, note: n })}>编辑</button>
                </div>
              </div>
            ))
          )}
        </div>
      </aside>

      <main
        className="reader"
        ref={readerRef}
        onWheel={() => {
          setFollow(false);
          setPopup(null);
          setTranslating(null);
        }}
        onTouchMove={() => {
          setFollow(false);
          setPopup(null);
        }}
      >
        <article className="page" onPointerUp={onPointerUp}>
          {chapter?.idx === shownIdx ? (
            chapter.paras.map((p, i) => {
              const content = p.sentences.map((s) => {
                const cls = ["s"];
                if (s.seq === state.seq) cls.push("on");
                if (!s.speak) cls.push("mute");
                if (notesBySeq.has(s.seq)) cls.push("noted");
                if (popup?.kind === "sentence" && popup.seq === s.seq) cls.push("picked");
                return (
                  <span key={s.seq}>
                    <span data-seq={s.seq} className={cls.join(" ")}>
                      {s.text}
                    </span>
                    {s.br ? <br /> : s.lang === "en" ? " " : null}
                  </span>
                );
              });
              return p.kind === "heading" ? <h2 key={i}>{content}</h2> : <p key={i}>{content}</p>;
            })
          ) : (
            <div className="center-note">加载中…</div>
          )}
        </article>
      </main>

      {popup && (
        <ActionMenu
          popup={popup}
          noted={notesBySeq.get(popup.seq)}
          canTranslate={settings.translate}
          onTranslate={() => translate(popup)}
          onPlay={() => playFrom(popup.seq)}
          onCopy={() => void copy(popup.text)}
          onNote={() => {
            setEditing({ seq: popup.seq, quote: popup.text });
            setPopup(null);
          }}
          onOpenNote={(n) => {
            setEditing({ seq: n.seq, quote: n.quote, note: n });
            setPopup(null);
          }}
        />
      )}

      {translating && (
        <TranslationCard
          t={translating}
          onClose={() => setTranslating(null)}
          onCopy={(text) => void copy(text)}
          onSaveNote={(draft) => {
            setEditing({ seq: translating.popup.seq, quote: translating.popup.text, draft });
            setTranslating(null);
          }}
        />
      )}

      {editing && (
        <NoteEditor
          editing={editing}
          onSave={(t) => void saveNote(t)}
          onDelete={editing.note ? () => void deleteNote(editing.note!) : undefined}
          onClose={() => setEditing(null)}
        />
      )}

      {toast && <div className="toast">{toast}</div>}

      {away && (
        <button className="follow-btn" onClick={backToCurrent}>
          <Icon name="target" /> 回到当前句
        </button>
      )}

      {panel && (
        <SettingsPanel settings={settings} bookId={book.id} onChange={onSettingsChange} onClose={() => setPanel(false)} />
      )}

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
            <SleepButton sleep={state.sleep} chapter={chIdx} onChange={(s) => engine.setSleep(s)} />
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

const SLEEP_MINUTES = [15, 30, 60];

function SleepButton({ sleep, chapter, onChange }: { sleep: Sleep; chapter: number; onChange: (s: Sleep) => void }) {
  const [open, setOpen] = useState(false);
  const [, tick] = useState(0);

  // Re-render every second while a countdown is shown.
  useEffect(() => {
    if (sleep?.kind !== "time") return;
    const id = window.setInterval(() => tick((n) => n + 1), 1000);
    return () => window.clearInterval(id);
  }, [sleep]);

  let label = "";
  if (sleep?.kind === "time") {
    const left = Math.max(0, Math.ceil((sleep.until - Date.now()) / 1000));
    label = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}`;
  } else if (sleep?.kind === "chapter") {
    label = "本章";
  }

  const choose = (s: Sleep) => {
    onChange(s);
    setOpen(false);
  };

  return (
    <div className="sleep">
      <button
        className={sleep ? "icon-btn sleep-btn on" : "icon-btn sleep-btn"}
        onClick={() => setOpen(!open)}
        title="定时停止"
        aria-label="定时停止"
        aria-expanded={open}
      >
        <Icon name="moon" />
        {label && <span className="sleep-label">{label}</span>}
      </button>
      {open && (
        <div className="menu" role="menu">
          <button role="menuitem" className={sleep ? "" : "on"} onClick={() => choose(null)}>
            不定时
          </button>
          {SLEEP_MINUTES.map((m) => (
            <button key={m} role="menuitem" onClick={() => choose({ kind: "time", until: Date.now() + m * 60_000 })}>
              {m} 分钟后
            </button>
          ))}
          <button
            role="menuitem"
            className={sleep?.kind === "chapter" ? "on" : ""}
            onClick={() => choose({ kind: "chapter", chapter })}
          >
            播完本章
          </button>
        </div>
      )}
    </div>
  );
}

function ActionMenu({
  popup,
  noted,
  canTranslate,
  onTranslate,
  onPlay,
  onCopy,
  onNote,
  onOpenNote,
}: {
  popup: Popup;
  noted: Note[] | undefined;
  canTranslate: boolean;
  onTranslate: () => void;
  onPlay: () => void;
  onCopy: () => void;
  onNote: () => void;
  onOpenNote: (n: Note) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: popup.x, top: popup.top - 48 });

  // Above the anchor when there is room, otherwise below; always inside the viewport.
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const left = Math.min(Math.max(8, popup.x - width / 2), window.innerWidth - width - 8);
    const top = popup.top - height - 10 > 60 ? popup.top - height - 10 : popup.bottom + 10;
    setPos({ left, top });
  }, [popup]);

  return (
    <div
      ref={ref}
      className="action-menu"
      role="menu"
      style={{ left: pos.left, top: pos.top }}
      onPointerUp={(e) => e.stopPropagation()}
    >
      <button role="menuitem" onClick={onPlay}>
        <Icon name="play" /> 从这里播放
      </button>
      {canTranslate && (
        <button role="menuitem" onClick={onTranslate}>
          <Icon name="translate" /> 翻译
        </button>
      )}
      {noted?.length ? (
        <button role="menuitem" onClick={() => onOpenNote(noted[0])}>
          <Icon name="note" /> 查看笔记
        </button>
      ) : null}
      <button role="menuitem" onClick={onNote}>
        <Icon name="note" /> 记笔记
      </button>
      <button role="menuitem" onClick={onCopy}>
        <Icon name="copy" /> 复制
      </button>
    </div>
  );
}

function NoteEditor({
  editing,
  onSave,
  onDelete,
  onClose,
}: {
  editing: Editing;
  onSave: (text: string) => void;
  onDelete?: () => void;
  onClose: () => void;
}) {
  const [text, setText] = useState(editing.note?.note ?? editing.draft ?? "");
  return (
    <div className="modal-scrim" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal" role="dialog" aria-label="笔记">
        <blockquote className="note-quote-view">{editing.quote}</blockquote>
        <textarea
          autoFocus
          rows={5}
          placeholder="写下你的想法（可留空，只保存摘录）"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") onClose();
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) onSave(text);
          }}
        />
        <div className="modal-actions">
          {onDelete && (
            <button className="btn-text danger" onClick={onDelete}>
              删除
            </button>
          )}
          <span className="muted small grow">Ctrl+Enter 保存</span>
          <button className="btn-text" onClick={onClose}>
            取消
          </button>
          <button className="btn" onClick={() => onSave(text)}>
            保存
          </button>
        </div>
      </div>
    </div>
  );
}

function TranslationCard({
  t,
  onClose,
  onCopy,
  onSaveNote,
}: {
  t: Translating;
  onClose: () => void;
  onCopy: (text: string) => void;
  onSaveNote: (draft: string) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const { popup, result, error } = t;

  // Below the text when there is room, otherwise above; re-placed as the content grows.
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const left = Math.min(Math.max(8, popup.x - width / 2), window.innerWidth - width - 8);
    const below = popup.bottom + 10;
    const top = below + height < window.innerHeight - 90 ? below : Math.max(60, popup.top - height - 10);
    setPos({ left, top });
  }, [popup, result, error]);

  const draft = result
    ? [result.translation, ...result.words.map((w) => `${w.term}${w.reading ? ` ${w.reading}` : ""}：${w.meaning}`), result.notes]
        .filter(Boolean)
        .join("\n")
    : "";

  return (
    <div
      ref={ref}
      className="tr-card"
      role="dialog"
      aria-label="翻译"
      style={pos ?? { left: popup.x, top: popup.bottom + 10, visibility: "hidden" }}
      onPointerUp={(e) => e.stopPropagation()}
    >
      <div className="tr-head">
        <span className="tr-source">{popup.text}</span>
        <button className="icon-btn small" onClick={onClose} aria-label="关闭">
          <Icon name="close" />
        </button>
      </div>
      {error ? (
        <p className="err small">{error}</p>
      ) : !result ? (
        <p className="muted small tr-loading">
          <span className="spinner dark" /> 正在翻译…
        </p>
      ) : (
        <>
          <p className="tr-main">{result.translation}</p>
          {result.words.length > 0 && (
            <ul className="tr-words">
              {result.words.map((w, i) => (
                <li key={i}>
                  <span className="tr-term">{w.term}</span>
                  {w.reading && <span className="muted"> {w.reading}</span>}
                  <div className="small">{w.meaning}</div>
                </li>
              ))}
            </ul>
          )}
          {result.notes && <p className="tr-notes small">{result.notes}</p>}
          <div className="tr-actions">
            <span className="muted small grow">Gemini{result.cached ? " · 缓存" : ""}</span>
            <button className="btn-text" onClick={() => onCopy(result.translation)}>
              复制译文
            </button>
            <button className="btn" onClick={() => onSaveNote(draft)}>
              存为笔记
            </button>
          </div>
        </>
      )}
    </div>
  );
}
