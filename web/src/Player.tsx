import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { api, type BookDetail, type ChapterInfo, type ChapterView, type HpStatus, type JaWord, type Note, type SettingsView, type Translation } from "./api";
import { Engine, type Sleep } from "./engine";
import { Cover } from "./Library";
import { ChapterReview, LookupCard, caretAt, highlightWord, markWords, marksEnabled, normalize, singleWord, wordAt } from "./HappyPath";
import { Icon } from "./icons";
import { furiganaEnabled } from "./prefs";
import { SettingsPanel } from "./Settings";

/** The action menu for a clicked sentence or a text selection. */
interface Popup {
  kind: "sentence" | "selection";
  seq: number;
  text: string;
  x: number;
  top: number;
  bottom: number;
  /** The English word tapped, or the English/Japanese word selected, for looking up in Happy Path. */
  word?: string;
  /** Where the tapped word is, to highlight it (a selection shows itself). */
  wordRange?: Range;
}

const SPOKEN_HIGHLIGHT = "auris-spoken";

/** Indent per table-of-contents level, in px. */
const TOC_INDENT = 14;

/** The table of contents as shown: entries under a folded entry are left out. */
function tocRows(chapters: ChapterInfo[], collapsed: Set<number>) {
  const rows: { c: ChapterInfo; parent: boolean }[] = [];
  // The entries the current one sits inside, and whether each is folded.
  const stack: { level: number; folded: boolean }[] = [];
  chapters.forEach((c, i) => {
    while (stack.length && stack[stack.length - 1].level >= c.level) stack.pop();
    const parent = (chapters[i + 1]?.level ?? 0) > c.level;
    if (!stack.some((s) => s.folded)) rows.push({ c, parent });
    stack.push({ level: c.level, folded: collapsed.has(c.idx) });
  });
  return rows;
}

/** The entries a chapter sits inside, outermost first. */
function tocAncestors(chapters: ChapterInfo[], idx: number): number[] {
  const path: ChapterInfo[] = [];
  for (const c of chapters) {
    while (path.length && path[path.length - 1].level >= c.level) path.pop();
    if (c.idx === idx) return path.map((p) => p.idx);
    path.push(c);
  }
  return [];
}

/** Text nodes of an element, leaving out ruby readings so offsets match the sentence's own text. */
function textWalker(el: Node): TreeWalker {
  return document.createTreeWalker(el, NodeFilter.SHOW_TEXT, {
    acceptNode: (n) => (n.parentElement?.closest("rt") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
  });
}

/** An element's text without its ruby readings. */
function plainText(el: Node | null | undefined): string {
  if (!el) return "";
  const walker = textWalker(el);
  let out = "";
  for (let node = walker.nextNode(); node; node = walker.nextNode()) out += node.textContent ?? "";
  return out;
}

/** The Japanese word under a screen point in a sentence element, by the words the server found. */
function jaWordAt(el: Element, words: JaWord[], x: number, y: number): { word: string; range: Range } | null {
  const caret = caretAt(x, y);
  if (!caret || !el.contains(caret.node)) return null;
  // A tap on a reading counts as a tap on the kanji under it.
  let { node, offset } = caret;
  const rt = node.parentElement?.closest("rt");
  if (rt) {
    const base = textWalker(rt.parentElement!).nextNode();
    if (!base) return null;
    [node, offset] = [base, 0];
  }
  const walker = textWalker(el);
  let at = 0;
  for (let n = walker.nextNode(); n && n !== node; n = walker.nextNode()) at += n.textContent?.length ?? 0;
  at += offset;
  // The caret falls between characters, so the word before it may be the one tapped.
  for (const w of words.filter((w) => w.from <= at && at <= w.to)) {
    const range = textRange(el, w.from, w.to);
    const hit = range && [...range.getClientRects()].some((r) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
    if (range && hit) return { word: w.lemma, range };
  }
  return null;
}

/** A range over characters `from..to` of an element's text, across the nodes it is split into. */
function textRange(el: Element, from: number, to: number): Range | null {
  const walker = textWalker(el);
  const range = document.createRange();
  let at = 0;
  let started = false;
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const len = node.textContent?.length ?? 0;
    if (!started && from < at + len) {
      range.setStart(node, from - at);
      started = true;
    }
    if (started && to <= at + len) {
      range.setEnd(node, to - at);
      return range;
    }
    at += len;
  }
  return null;
}

/** Where the sentence being read stays while following, as a share of the reader's height. */
const FOLLOW_ANCHOR = 0.33;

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
  onSettingsOpen,
  onBookRateChange,
  onBack,
}: {
  engine: Engine;
  book: BookDetail;
  settings: SettingsView;
  onSettingsChange: (patch: Partial<SettingsView["settings"]>) => void;
  /** The voice panel opened: fetch the voices again. */
  onSettingsOpen: () => void;
  /** This book's own rate; null follows the default. */
  onBookRateChange: (rate: number | null) => void;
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
  /** Table-of-contents entries whose sub-entries are folded away. */
  const [collapsed, setCollapsed] = useState<Set<number>>(() => new Set());
  const toggleToc = (idx: number) =>
    setCollapsed((cur) => {
      const next = new Set(cur);
      if (!next.delete(idx)) next.add(idx);
      return next;
    });
  const [panel, setPanel] = useState(false);
  const [notes, setNotes] = useState<Note[]>([]);
  const [popup, setPopup] = useState<Popup | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [translating, setTranslating] = useState<Translating | null>(null);
  const [hpEnabled, setHpEnabled] = useState(false);
  const [lookingUp, setLookingUp] = useState<Popup | null>(null);
  const [marks, setMarks] = useState<Map<string, HpStatus>>(new Map());
  /** Bumped to fetch the chapter's marks again (after taking back "I know this"). */
  const [marksVersion, setMarksVersion] = useState(0);
  /** A word just marked known, offered for undo while the toast shows. */
  const [undoKnown, setUndoKnown] = useState<{ seq: number; term: string } | null>(null);
  const [scrollTarget, setScrollTarget] = useState<number | null>(null);
  const readerRef = useRef<HTMLDivElement>(null);
  const tocRef = useRef<HTMLDivElement>(null);

  // The word being spoken, marked as the voice reaches it.
  useEffect(() => {
    if (!("highlights" in CSS)) return;
    const off = engine.onWord((w) => {
      const el = w && readerRef.current?.querySelector(`[data-seq="${w.seq}"]`);
      const range = el ? textRange(el, w.from, w.to) : null;
      if (range) CSS.highlights.set(SPOKEN_HIGHLIGHT, new Highlight(range));
      else CSS.highlights.delete(SPOKEN_HIGHLIGHT);
    });
    return () => {
      off();
      CSS.highlights.delete(SPOKEN_HIGHLIGHT);
    };
  }, [engine]);

  // The word a menu or lookup card is about stands out from its sentence.
  const wordRange = hpEnabled ? (lookingUp?.wordRange ?? popup?.wordRange) : undefined;
  useEffect(() => {
    highlightWord(wordRange);
    return () => highlightWord(undefined);
  }, [wordRange]);

  useEffect(() => {
    api.notes(book.key).then(setNotes, () => undefined);
    api.hpStatus().then((s) => setHpEnabled(s.configured), () => undefined);
  }, [book.key]);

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

  const furigana = furiganaEnabled();
  const hasEnglish = !!chapter?.paras.some((p) => p.sentences.some((x) => x.lang === "en"));

  // Light underlines for words not learned yet; Happy Path records nothing for this.
  useEffect(() => {
    setMarks(new Map());
    if (!hpEnabled || !hasEnglish || !marksEnabled() || chapter?.idx !== shownIdx) return;
    let live = true;
    api.hpMarks(book.key, shownIdx).then(
      (r) => live && setMarks(new Map(Object.entries(r.marks))),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [hpEnabled, hasEnglish, chapter, shownIdx, book.key, marksVersion]);

  /** Tells Happy Path the user knows a word (or takes it back); the underline follows at once. */
  const markKnown = async (seq: number, term: string, known: boolean): Promise<boolean> => {
    try {
      const r = await api.hpKnown({ book: book.key, seq, term, known });
      if (known) {
        setMarks((m) => {
          const next = new Map(m);
          next.delete(normalize(term));
          next.delete(normalize(r.lemma));
          return next;
        });
        setUndoKnown({ seq, term });
        setToast(`已标为认识「${term}」`);
      } else {
        setMarksVersion((v) => v + 1);
        setUndoKnown(null);
        setToast(`已撤销「${term}」`);
      }
      return true;
    } catch (e) {
      setUndoKnown(null);
      setToast((e as Error).message);
      return false;
    }
  };

  // Playback caught up with the chapter being browsed.
  useEffect(() => {
    if (viewIdx === chIdx) setViewIdx(null);
  }, [viewIdx, chIdx]);

  // Keep the current sentence pinned a third of the way down, so the page
  // moves under it, unless the reader scrolled or browsed away.
  useEffect(() => {
    const reader = readerRef.current;
    const el = reader?.querySelector(`[data-seq="${state.seq}"]`);
    if (!follow || viewIdx !== null || chapter?.idx !== chIdx || !reader || !el) return;
    const top = reader.scrollTop + el.getBoundingClientRect().top - reader.getBoundingClientRect().top;
    reader.scrollTo({ top: Math.max(0, top - reader.clientHeight * FOLLOW_ANCHOR), behavior: "smooth" });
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

  // The chapter on screen is never folded away in the table of contents.
  useEffect(() => {
    const up = tocAncestors(engine.outline.chapters, shownIdx);
    setCollapsed((cur) => (up.some((i) => cur.has(i)) ? new Set([...cur].filter((i) => !up.includes(i))) : cur));
  }, [engine, shownIdx]);

  useEffect(() => {
    tocRef.current?.querySelector(".toc-item.on")?.scrollIntoView({ block: "center" });
  }, [shownIdx, tocOpen, side]);

  useEffect(() => {
    if (!toast) return;
    // Long enough to reach the undo button when there is one.
    const id = window.setTimeout(
      () => {
        setToast(null);
        setUndoKnown(null);
      },
      undoKnown ? 8000 : 1800,
    );
    return () => window.clearTimeout(id);
  }, [toast, undoKnown]);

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
      const text = sel && !sel.isCollapsed ? plainText(sel.getRangeAt(0).cloneContents()).trim() : "";
      if (sel && text) {
        const range = sel.getRangeAt(0);
        const node = range.startContainer;
        const el = (node instanceof Element ? node : node.parentElement)?.closest<HTMLElement>("[data-seq]");
        if (!el) return;
        const r = range.getBoundingClientRect();
        const word = singleWord(text, el.dataset.lang) ?? undefined;
        setPopup({ kind: "selection", seq: Number(el.dataset.seq), text, x: r.left + r.width / 2, top: r.top, bottom: r.bottom, word });
        return;
      }
      const el = target.closest<HTMLElement>("[data-seq]");
      if (!el) return setPopup(null);
      const seq = Number(el.dataset.seq);
      const words = chapter?.paras.flatMap((p) => p.sentences).find((x) => x.seq === seq)?.words;
      const hit = el.dataset.lang === "en" ? wordAt(clientX, clientY) : words ? jaWordAt(el, words, clientX, clientY) : null;
      setPopup((cur) =>
        cur?.kind === "sentence" && cur.seq === seq
          ? null
          : {
              kind: "sentence",
              seq,
              text: plainText(el),
              x: clientX,
              top: clientY - 14,
              bottom: clientY + 14,
              word: hit?.word,
              wordRange: hit?.range,
            },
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
    const context = plainText(el?.closest("p, h2"));
    setTranslating({ popup: p, result: null, error: null });
    api.translate({ text: p.text, context, book: book.key, seq: p.seq }).then(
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
        const created = await api.addNote(book.key, { seq: editing.seq, quote: editing.quote, note: text });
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
    onBookRateChange(rate);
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
        <button
          className="icon-btn"
          onClick={() => {
            if (!panel) onSettingsOpen();
            setPanel(!panel);
          }}
          title="声音与语速"
          aria-label="设置"
        >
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
            tocRows(engine.outline.chapters, collapsed).map(({ c, parent }) => (
              <div key={c.idx} className="toc-row" style={{ paddingLeft: c.level * TOC_INDENT }}>
                {parent ? (
                  <button
                    className={collapsed.has(c.idx) ? "toc-caret" : "toc-caret open"}
                    onClick={() => toggleToc(c.idx)}
                    aria-label={collapsed.has(c.idx) ? "展开" : "收起"}
                    aria-expanded={!collapsed.has(c.idx)}
                  >
                    <Icon name="chevron" />
                  </button>
                ) : (
                  <span className="toc-caret" aria-hidden />
                )}
                <button
                  className={`toc-item${parent ? " parent" : ""}${c.idx === shownIdx ? " on" : ""}${c.idx === chIdx ? " playing" : ""}`}
                  onClick={() => openChapter(c.idx, c.first_seq)}
                >
                  {c.title}
                </button>
              </div>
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
        onPointerDown={(e) => {
          // Grabbing the scrollbar, which lies past the content width, is scrolling too.
          const el = e.currentTarget;
          if (e.clientX >= el.getBoundingClientRect().left + el.clientWidth) setFollow(false);
        }}
      >
        <article className="page" onPointerUp={onPointerUp}>
          {chapter?.idx === shownIdx ? (
            chapter.paras.map((p, i) => {
              if (p.kind === "image") {
                const s = p.sentences[0];
                return (
                  <figure key={i} className="pic">
                    <img src={api.imageUrl(book.key, s.text)} alt="" loading="lazy" />
                  </figure>
                );
              }
              const content = p.sentences.map((s) => {
                const cls = ["s"];
                if (s.seq === state.seq) cls.push("on");
                if (!s.speak) cls.push("mute");
                if (notesBySeq.has(s.seq)) cls.push("noted");
                if (popup?.kind === "sentence" && popup.seq === s.seq) cls.push("picked");
                return (
                  <span key={s.seq}>
                    <span data-seq={s.seq} data-lang={s.lang} lang={s.lang} className={cls.join(" ")}>
                      {s.lang === "en"
                        ? markWords(s.text, marks)
                        : furigana && s.ruby
                          ? s.ruby.map((part, k) =>
                              part.hidden ? (
                                <span key={k} hidden>
                                  {part.text}
                                </span>
                              ) : part.rt ? (
                                <ruby key={k}>
                                  {part.text}
                                  <rt>{part.rt}</rt>
                                </ruby>
                              ) : (
                                part.text
                              ),
                            )
                          : s.text}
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
          {hpEnabled && chapter?.idx === shownIdx && hasEnglish && <ChapterReview bookKey={book.key} chapter={shownIdx} />}
        </article>
      </main>

      {popup && (
        <ActionMenu
          popup={popup}
          noted={notesBySeq.get(popup.seq)}
          canTranslate={settings.translate}
          lookupWord={hpEnabled ? popup.word : undefined}
          knownWord={hpEnabled && popup.word && marks.has(normalize(popup.word)) ? popup.word : undefined}
          onKnown={() => {
            const p = popup;
            setPopup(null);
            window.getSelection()?.removeAllRanges();
            void markKnown(p.seq, p.word!, true);
          }}
          onLookup={() => {
            setLookingUp(popup);
            setPopup(null);
            window.getSelection()?.removeAllRanges();
          }}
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

      {lookingUp?.word && (
        <LookupCard
          lookup={() => api.hpLookup({ book: book.key, seq: lookingUp.seq, term: lookingUp.word! })}
          term={lookingUp.word}
          anchor={lookingUp}
          canExplain={settings.translate}
          onExplain={() => {
            const p = lookingUp;
            setLookingUp(null);
            translate({ ...p, text: p.word ?? p.text });
          }}
          onKnown={() => markKnown(lookingUp.seq, lookingUp.word!, true)}
          onClose={() => setLookingUp(null)}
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

      {toast && (
        <div className="toast">
          {toast}
          {undoKnown && (
            <button className="toast-action" onClick={() => void markKnown(undoKnown.seq, undoKnown.term, false)}>
              撤销
            </button>
          )}
        </div>
      )}

      {away && (
        <button className="follow-btn" onClick={backToCurrent}>
          <Icon name="target" /> 回到当前句
        </button>
      )}

      {panel && (
        <SettingsPanel
          settings={settings}
          bookKey={book.key}
          bookRate={book.rate}
          onBookRateChange={onBookRateChange}
          onChange={onSettingsChange}
          onClose={() => setPanel(false)}
        />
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
            <span className="rate-value" title={book.rate === null ? "跟随默认语速" : "本书语速"}>
              {state.rate.toFixed(1)}×
            </span>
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
  lookupWord,
  knownWord,
  onKnown,
  onLookup,
  onTranslate,
  onPlay,
  onCopy,
  onNote,
  onOpenNote,
}: {
  popup: Popup;
  noted: Note[] | undefined;
  canTranslate: boolean;
  /** Set when there is a word to look up and Happy Path is connected. */
  lookupWord?: string;
  /** Set when that word is underlined as not learned yet. */
  knownWord?: string;
  onKnown: () => void;
  onLookup: () => void;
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
      {lookupWord && (
        <button role="menuitem" onClick={onLookup}>
          <Icon name="book" /> 查词「{lookupWord}」
        </button>
      )}
      {knownWord && (
        <button role="menuitem" onClick={onKnown}>
          <Icon name="check" /> 我认识「{knownWord}」
        </button>
      )}
      <button role="menuitem" onClick={onPlay}>
        <Icon name="play" /> 从这里播放
      </button>
      {/* A selected word goes to the dictionary above; the model is for sentences. */}
      {canTranslate && !(lookupWord && popup.kind === "selection") && (
        <button role="menuitem" onClick={onTranslate}>
          <Icon name="translate" /> {popup.kind === "sentence" ? "翻译这句" : "翻译"}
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

export function NoteEditor({
  editing,
  onSave,
  onDelete,
  onClose,
}: {
  editing: { quote: string; note?: { note: string }; draft?: string };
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

export function TranslationCard({
  t,
  onClose,
  onCopy,
  onSaveNote,
}: {
  t: { popup: { text: string; x: number; top: number; bottom: number }; result: Translation | null; error: string | null };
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
