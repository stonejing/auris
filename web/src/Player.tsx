import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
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
/** Chapters kept on the page at once; reading on past them drops the farthest. */
const MAX_PAGES = 5;
/** The next chapter is fetched this many screens before the page runs out. */
const LOAD_AHEAD_SCREENS = 1.5;

function hasEnglish(c: ChapterView) {
  return c.paras.some((p) => p.sentences.some((x) => x.lang === "en"));
}

/** `pages` with a chapter added at one end, the other end trimmed to `MAX_PAGES`. */
function addPage(pages: ChapterView[], c: ChapterView, end: "start" | "end") {
  return end === "end" ? [...pages, c].slice(-MAX_PAGES) : [c, ...pages].slice(0, MAX_PAGES);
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
  /** The chapter that must be on the page. */
  const anchorIdx = viewIdx ?? chIdx;
  const chInfo = engine.chapterInfo(chIdx);
  /** Consecutive chapters on the page, so reading runs on across a chapter's end. */
  const [pages, setPages] = useState<ChapterView[]>([]);
  /** The chapter at the reading line, as the page scrolls. */
  const [visibleIdx, setVisibleIdx] = useState<number | null>(null);
  const onPage = (idx: number) => pages.some((c) => c.idx === idx);
  /** The chapter on screen: the title, the table of contents and Happy Path follow it. */
  const shownIdx = visibleIdx !== null && onPage(visibleIdx) ? visibleIdx : anchorIdx;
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
  /** Happy Path's underlines, per chapter on the page. */
  const [chMarks, setChMarks] = useState<Map<number, Map<string, HpStatus>>>(() => new Map());
  const marksAsked = useRef<{ version: number; chapters: Set<number> }>({ version: 0, chapters: new Set() });
  /** Bumped to fetch the chapter's marks again (after taking back "I know this"). */
  const [marksVersion, setMarksVersion] = useState(0);
  /** A word just marked known, offered for undo while the toast shows. */
  const [undoKnown, setUndoKnown] = useState<{ seq: number; term: string } | null>(null);
  const [scrollTarget, setScrollTarget] = useState<number | null>(null);
  const readerRef = useRef<HTMLDivElement>(null);
  const tocRef = useRef<HTMLDivElement>(null);
  /** What was at the top of the screen before chapters were added or dropped above it, to keep it there. */
  const keep = useRef<{ el: Element; top: number } | null>(null);
  /** A chapter to show from its start once it is on the page. */
  const jumpTo = useRef<number | null>(null);
  const extending = useRef(false);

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

  // The anchor chapter joins the page: next to it when playback runs on into
  // the chapter after (or before) what is there, else in place of it all.
  useEffect(() => {
    if (onPage(anchorIdx)) return;
    let live = true;
    engine.loadChapter(anchorIdx).then((c) => {
      if (!live) return;
      setPages((cur) => {
        if (cur.at(-1)?.idx === c.idx - 1) return addPage(cur, c, "end");
        if (cur[0]?.idx === c.idx + 1) return keepPlace(addPage(cur, c, "start"));
        setPopup(null);
        // From its top, not wherever the old page was scrolled to; following then moves on to the sentence.
        jumpTo.current = c.idx;
        return [c];
      });
    });
    return () => {
      live = false;
    };
  }, [engine, anchorIdx, pages]);

  /** Notes what is at the top of the screen, so it stays put when `next` changes the page above it. */
  function keepPlace<T>(next: T): T {
    const reader = readerRef.current;
    if (reader) {
      // The first chapter still on screen: it moves exactly as much as what is shown of it.
      const top = reader.getBoundingClientRect().top;
      const el = [...reader.querySelectorAll("section[data-ch]")].find((s) => s.getBoundingClientRect().bottom > top);
      if (el) keep.current = { el, top: el.getBoundingClientRect().top };
    }
    return next;
  }

  /** Fetches the chapter after (or before) the page's, when scrolling nears that end. */
  const extend = (dir: 1 | -1) => {
    const idx = dir === 1 ? (pages.at(-1)?.idx ?? -1) + 1 : (pages[0]?.idx ?? 0) - 1;
    if (extending.current || pages.length === 0 || idx < 0 || idx >= engine.outline.chapters.length) return;
    extending.current = true;
    engine
      .loadChapter(idx)
      .then((c) =>
        setPages((cur) => {
          if (dir === 1 ? cur.at(-1)?.idx !== idx - 1 : cur[0]?.idx !== idx + 1) return cur;
          // Adding at the end drops the first chapter once there are too many, above the screen too.
          return keepPlace(addPage(cur, c, dir === 1 ? "end" : "start"));
        }),
      )
      .catch(() => undefined)
      .finally(() => (extending.current = false));
  };

  /** Loads more as the page nears either end, and notes which chapter is being read. */
  const onScroll = () => {
    const reader = readerRef.current;
    if (!reader) return;
    const screen = reader.clientHeight;
    if (reader.scrollHeight - reader.scrollTop - screen < screen * LOAD_AHEAD_SCREENS) extend(1);
    else if (reader.scrollTop < screen) extend(-1);
    const line = reader.getBoundingClientRect().top + screen * FOLLOW_ANCHOR;
    let idx: number | null = null;
    for (const s of reader.querySelectorAll<HTMLElement>("section[data-ch]")) {
      if (s.getBoundingClientRect().top > line) break;
      idx = Number(s.dataset.ch);
    }
    setVisibleIdx(idx ?? pages[0]?.idx ?? null);
  };

  // After chapters come or go: put back what was at the top of the screen, show
  // a chapter asked for from its start, and fill the screen if it is not full.
  useLayoutEffect(() => {
    const reader = readerRef.current;
    if (!reader) return;
    const kept = keep.current;
    keep.current = null;
    if (kept?.el.isConnected) {
      const moved = kept.el.getBoundingClientRect().top - kept.top;
      if (moved) reader.scrollTo({ top: reader.scrollTop + moved, behavior: "instant" });
    }
    if (jumpTo.current !== null) {
      const s = reader.querySelector<HTMLElement>(`section[data-ch="${jumpTo.current}"]`);
      if (s) {
        reader.scrollTo({ top: s.offsetTop, behavior: "instant" });
        jumpTo.current = null;
      }
    }
    onScroll();
  }, [pages]);

  // Scrolling into another chapter browses it, as picking it in the table of contents does.
  useEffect(() => {
    if (!follow && visibleIdx !== null) setViewIdx(visibleIdx === chIdx ? null : visibleIdx);
  }, [follow, visibleIdx, chIdx]);

  const furigana = furiganaEnabled();

  // Light underlines for words not learned yet; Happy Path records nothing for this.
  useEffect(() => {
    marksAsked.current = { version: marksVersion, chapters: new Set() };
    setChMarks(new Map());
  }, [book.key, marksVersion]);
  useEffect(() => {
    if (!hpEnabled || !marksEnabled()) return;
    const asked = marksAsked.current;
    for (const c of pages) {
      if (asked.chapters.has(c.idx) || !hasEnglish(c)) continue;
      asked.chapters.add(c.idx);
      api.hpMarks(book.key, c.idx).then(
        (r) => asked === marksAsked.current && setChMarks((m) => new Map(m).set(c.idx, new Map(Object.entries(r.marks)))),
        () => asked.chapters.delete(c.idx),
      );
    }
  }, [hpEnabled, pages, book.key, chMarks]);
  const marks = useMemo(() => {
    const all = new Map<string, HpStatus>();
    for (const m of chMarks.values()) for (const [k, v] of m) all.set(k, v);
    return all;
  }, [chMarks]);

  /** Tells Happy Path the user knows a word (or takes it back); the underline follows at once. */
  const markKnown = async (seq: number, term: string, known: boolean): Promise<boolean> => {
    try {
      const r = await api.hpKnown({ book: book.key, seq, term, known });
      if (known) {
        setChMarks((cur) => {
          const next = new Map<number, Map<string, HpStatus>>();
          for (const [idx, m] of cur) {
            const left = new Map(m);
            left.delete(normalize(term));
            left.delete(normalize(r.lemma));
            next.set(idx, left);
          }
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
    if (!follow || viewIdx !== null || !reader || !el) return;
    const top = reader.scrollTop + el.getBoundingClientRect().top - reader.getBoundingClientRect().top;
    reader.scrollTo({ top: Math.max(0, top - reader.clientHeight * FOLLOW_ANCHOR), behavior: "smooth" });
  }, [state.seq, pages, follow, viewIdx]);

  // Jump to a note's sentence once its chapter is on screen.
  useEffect(() => {
    if (scrollTarget === null) return;
    const el = readerRef.current?.querySelector(`[data-seq="${scrollTarget}"]`);
    // Wait for its chapter to come onto the page.
    if (!el && !onPage(engine.chapterIndexOf(scrollTarget))) return;
    setScrollTarget(null);
    if (!el) return;
    el.scrollIntoView({ block: "center" });
    el.classList.add("flash");
    window.setTimeout(() => el.classList.remove("flash"), 1600);
  }, [scrollTarget, pages, engine]);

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
      setVisibleIdx(idx);
      setFollow(false);
      // Shown from its start: now if it is on the page, else once it is.
      const s = readerRef.current?.querySelector<HTMLElement>(`section[data-ch="${idx}"]`);
      if (s) readerRef.current?.scrollTo({ top: s.offsetTop, behavior: "instant" });
      else jumpTo.current = idx;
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
      const words = pages
        .flatMap((c) => c.paras)
        .flatMap((p) => p.sentences)
        .find((x) => x.seq === seq)?.words;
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
  // Worked out again on every sentence and rate change, which re-render this.
  const left = engine.timeLeft();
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
            <>
              <div className="notes-bar">
                <a className="btn-text small" href={api.exportBookNotesUrl(book.key)} download={`${book.title}-notes.md`}>
                  导出 Markdown 笔记
                </a>
              </div>
              {notes.map((n) => (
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
              ))}
            </>
          )}
        </div>
      </aside>

      <main
        className="reader"
        ref={readerRef}
        onScroll={onScroll}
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
          {pages.length > 0 ? (
            pages.map((c) => (
              <section key={c.idx} data-ch={c.idx} className="chapter">
                {c.paras.map((p, i) => {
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
                })}
                {hpEnabled && hasEnglish(c) && <ChapterReview bookKey={book.key} chapter={c.idx} />}
              </section>
            ))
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
          lookupWord={hpEnabled ? popup.word : undefined}
          saveVocabWord={!hpEnabled ? popup.word : undefined}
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
          onSaveVocab={() => {
            const p = popup;
            setPopup(null);
            window.getSelection()?.removeAllRanges();
            const el = readerRef.current?.querySelector<HTMLElement>(`[data-seq="${p.seq}"]`);
            const lang = el?.dataset.lang ?? "en";
            const context = plainText(el);
            void api
              .addVocab({ term: p.word!, language: lang, context, book: book.key, book_title: book.title, seq: p.seq })
              .then(
                () => setToast(`已将「${p.word}」加入生词本`),
                (e: Error) => setToast(e.message),
              );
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
          onSaveVocab={(w) => {
            const el = readerRef.current?.querySelector<HTMLElement>(`[data-seq="${translating.popup.seq}"]`);
            const context = plainText(el);
            void api
              .addVocab({
                term: w.term,
                reading: w.reading,
                meaning: w.meaning,
                language: translating.result?.source ?? el?.dataset.lang ?? "en",
                context,
                book: book.key,
                book_title: book.title,
                seq: translating.popup.seq,
              })
              .then(
                () => setToast(`已收藏「${w.term}」到生词本`),
                (e: Error) => setToast(e.message),
              );
          }}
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
          cloudWanted={book.cloud_wanted}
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
                {state.error ? (
                  <span className="err">{state.error}</span>
                ) : (
                  <span title={`第 ${state.seq + 1} / ${total} 句`}>
                    {Math.round(pct)}%
                    {left && ` · 本章还剩${duration(left.chapter)} · 全书还剩${duration(left.book)}`}
                  </span>
                )}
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
            <SleepButton
              sleep={state.sleep}
              chapter={chIdx}
              chapterLeft={left?.chapter ?? null}
              onChange={(s) => engine.setSleep(s)}
            />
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

/** A length of time as a listener says it: "8 分钟", "6 小时 20 分". */
export function duration(seconds: number): string {
  const minutes = Math.round(seconds / 60);
  if (minutes < 1) return "不到 1 分钟";
  if (minutes < 60) return ` ${minutes} 分钟`;
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return m ? ` ${h} 小时 ${m} 分` : ` ${h} 小时`;
}

function SleepButton({
  sleep,
  chapter,
  chapterLeft,
  onChange,
}: {
  sleep: Sleep;
  chapter: number;
  /** Seconds left in the chapter, if known. */
  chapterLeft: number | null;
  onChange: (s: Sleep) => void;
}) {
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
            播完本章{chapterLeft !== null && <span className="muted">（约{duration(chapterLeft)}）</span>}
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
  saveVocabWord,
  knownWord,
  onKnown,
  onLookup,
  onSaveVocab,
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
  /** Set when Happy Path is not connected, offering the built-in vocabulary book. */
  saveVocabWord?: string;
  /** Set when that word is underlined as not learned yet. */
  knownWord?: string;
  onKnown: () => void;
  onLookup: () => void;
  onSaveVocab: () => void;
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
      {saveVocabWord && (
        <button role="menuitem" onClick={onSaveVocab}>
          <Icon name="book" /> 加入生词本「{saveVocabWord}」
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
  onSaveVocab,
}: {
  t: { popup: { text: string; x: number; top: number; bottom: number }; result: Translation | null; error: string | null };
  onClose: () => void;
  onCopy: (text: string) => void;
  onSaveNote: (draft: string) => void;
  onSaveVocab?: (word: { term: string; reading: string; meaning: string }) => void;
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
                  <div className="tr-word-head">
                    <span className="tr-term">{w.term}</span>
                    {w.reading && <span className="muted"> {w.reading}</span>}
                    {onSaveVocab && (
                      <button className="btn-text small" onClick={() => onSaveVocab(w)}>
                        + 生词本
                      </button>
                    )}
                  </div>
                  <div className="small">{w.meaning}</div>
                </li>
              ))}
            </ul>
          )}
          {result.notes && <p className="tr-notes small">{result.notes}</p>}
          <div className="tr-actions">
            <span className="muted small grow">AI 翻译{result.cached ? " · 缓存" : ""}</span>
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
