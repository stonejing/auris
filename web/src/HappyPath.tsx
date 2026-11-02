import { type ReactNode, useEffect, useRef, useState } from "react";
import { api, type HpLookup, type HpStatus, type HpWord } from "./api";
import { Icon } from "./icons";

const MARKS_KEY = "auris.hpMarks";

/** Whether to underline words the user has not learned yet (a per-device preference). */
export function marksEnabled(): boolean {
  try {
    return localStorage.getItem(MARKS_KEY) !== "off";
  } catch {
    return true;
  }
}

export function setMarksEnabled(on: boolean) {
  try {
    localStorage.setItem(MARKS_KEY, on ? "on" : "off");
  } catch {
    // Storage unavailable; the preference just won't stick.
  }
}

const WORD = /[A-Za-z][A-Za-z'’-]*/g;

/** The same normalization the server uses for chapter marks: lowercase, no possessive. */
export function normalize(word: string): string {
  return word.replace(/’/g, "'").split("'")[0].toLowerCase();
}

/** English text with not-yet-learned words wrapped for a light underline. */
export function markWords(text: string, marks: Map<string, HpStatus>): ReactNode {
  if (marks.size === 0) return text;
  const out: ReactNode[] = [];
  let last = 0;
  for (const m of text.matchAll(WORD)) {
    const status = marks.get(normalize(m[0]));
    if (!status) continue;
    const at = m.index ?? 0;
    if (at > last) out.push(text.slice(last, at));
    out.push(
      <span key={at} className={`w w-${status}`}>
        {m[0]}
      </span>,
    );
    last = at + m[0].length;
  }
  if (out.length === 0) return text;
  out.push(text.slice(last));
  return out;
}

type CaretDoc = Document & {
  caretPositionFromPoint?: (x: number, y: number) => { offsetNode: Node; offset: number } | null;
  caretRangeFromPoint?: (x: number, y: number) => Range | null;
};

/** The text position under a screen point. */
export function caretAt(x: number, y: number): { node: Node; offset: number } | null {
  const doc = document as CaretDoc;
  const pos = doc.caretPositionFromPoint?.(x, y);
  if (pos) return { node: pos.offsetNode, offset: pos.offset };
  const r = doc.caretRangeFromPoint?.(x, y);
  return r ? { node: r.startContainer, offset: r.startOffset } : null;
}

/** The English word under a screen point, and where it is in the text, if any. */
export function wordAt(x: number, y: number): { word: string; range: Range } | null {
  const caret = caretAt(x, y);
  if (!caret || caret.node.nodeType !== Node.TEXT_NODE) return null;
  const { node, offset } = caret;
  const text = node.textContent ?? "";
  const isWordChar = (c: string | undefined) => !!c && /[A-Za-z'’-]/.test(c);
  let a = offset;
  let b = offset;
  while (a > 0 && isWordChar(text[a - 1])) a--;
  while (b < text.length && isWordChar(text[b])) b++;
  // Quotes and dashes around the word are not part of it.
  while (a < b && /['’-]/.test(text[a])) a++;
  while (b > a && /['’-]/.test(text[b - 1])) b--;
  const word = text.slice(a, b);
  if (!/^[A-Za-z][A-Za-z'’-]{0,60}$/.test(word)) return null;
  const range = document.createRange();
  range.setStart(node, a);
  range.setEnd(node, b);
  return { word, range };
}

const WORD_HIGHLIGHT = "auris-word";

/** Highlights one word in the text without touching the DOM (CSS Custom Highlight API), or clears it. */
export function highlightWord(range: Range | undefined) {
  if (!("highlights" in CSS)) return;
  if (range) CSS.highlights.set(WORD_HIGHLIGHT, new Highlight(range));
  else CSS.highlights.delete(WORD_HIGHLIGHT);
}

/**
 * A selection Happy Path can look up as one word: an English word (hyphens
 * allowed) or a short run of Japanese. Japanese is matched as written, so a
 * dictionary form finds an entry and an inflected one may not.
 */
export function singleWord(text: string, lang: string | undefined): string | null {
  const t = text.trim();
  if (lang === "en") return /^[A-Za-z][A-Za-z'’-]{0,60}$/.test(t) ? t : null;
  if (lang === "ja") return /^[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}ー々]{1,12}$/u.test(t) ? t : null;
  return null;
}

const STATUS_LABEL: Record<HpStatus, string> = {
  unseen: "没学过",
  new: "已在复习队列",
  learning: "正在学",
  known: "已掌握",
  unlisted: "词库没有",
};

export function StatusChip({ status }: { status: HpStatus }) {
  return <span className={`hp-chip hp-${status}`}>{STATUS_LABEL[status]}</span>;
}

interface Anchor {
  x: number;
  top: number;
  bottom: number;
}

/** Looks a word up in Happy Path (which also queues it for review) and shows the result. */
export function LookupCard({
  lookup,
  term,
  anchor,
  canExplain,
  onExplain,
  onKnown,
  onClose,
}: {
  /** Asks Happy Path about `term` once, when the card opens. */
  lookup: () => Promise<HpLookup>;
  term: string;
  anchor: Anchor;
  /** Gemini is configured, for words Happy Path does not have. */
  canExplain: boolean;
  onExplain: () => void;
  /** Tells Happy Path the user knows the word; resolves to whether that worked. */
  onKnown: () => Promise<boolean>;
  onClose: () => void;
}) {
  const [marking, setMarking] = useState(false);
  const markKnown = async () => {
    setMarking(true);
    if (await onKnown()) onClose();
    else setMarking(false);
  };
  const [result, setResult] = useState<HpLookup | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  // A card is for one word: looking it up again would record a second lookup.
  const lookupRef = useRef(lookup);
  useEffect(() => {
    let live = true;
    lookupRef.current().then(
      (r) => live && setResult(r),
      (e: Error) => live && setError(e.message),
    );
    return () => {
      live = false;
    };
  }, [term]);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    const left = Math.min(Math.max(8, anchor.x - width / 2), window.innerWidth - width - 8);
    const below = anchor.bottom + 10;
    const top = below + height < window.innerHeight - 90 ? below : Math.max(60, anchor.top - height - 10);
    setPos({ left, top });
  }, [anchor, result, error]);

  let body: ReactNode;
  if (error) {
    body = <p className="err small">{error}</p>;
  } else if (!result) {
    body = (
      <p className="muted small tr-loading">
        <span className="spinner dark" /> 正在查 Happy Path…
      </p>
    );
  } else if (result.pending) {
    body = <p className="small">Happy Path 暂时连不上，这个词已经记下，连上后会自动补发。</p>;
  } else if (!result.found) {
    body = (
      <>
        <p className="small">Happy Path 词库里没有这个词{result.status === "unlisted" ? "（已记为一次查词）" : ""}。</p>
        {canExplain && (
          <div className="tr-actions">
            <span className="grow" />
            <button className="btn" onClick={onExplain}>
              用 Gemini 解释
            </button>
          </div>
        )}
      </>
    );
  } else {
    body = (
      <>
        <div className="hp-head">
          {result.lemma && <span className="small">原形 <strong>{result.lemma}</strong></span>}
          {result.reading && <span className="muted">{result.reading}</span>}
          <StatusChip status={result.status} />
          {result.queued && <span className="ok small">已加入今天的复习</span>}
        </div>
        <div className="hp-meaning">
          {(result.meaning ?? "").split("\n").map((line, i) => (
            <div key={i}>{line}</div>
          ))}
        </div>
        {result.example && (
          <div className="hp-example small">
            <div>{result.example.sentence}</div>
            {result.example.translation && <div className="muted">{result.example.translation}</div>}
          </div>
        )}
        <div className="tr-actions">
          <span className="muted small grow">Happy Path</span>
          {result.status !== "known" && (
            <button className="btn-text" disabled={marking} onClick={() => void markKnown()}>
              我认识
            </button>
          )}
          {canExplain && (
            <button className="btn-text" onClick={onExplain}>
              本句中的意思
            </button>
          )}
        </div>
      </>
    );
  }

  return (
    <div
      ref={ref}
      className="tr-card"
      role="dialog"
      aria-label="查词"
      style={pos ?? { left: anchor.x, top: anchor.bottom + 10, visibility: "hidden" }}
      onPointerUp={(e) => e.stopPropagation()}
    >
      <div className="tr-head">
        <span className="tr-term hp-term">{term}</span>
        <button className="icon-btn small" onClick={onClose} aria-label="关闭">
          <Icon name="close" />
        </button>
      </div>
      {body}
    </div>
  );
}

/** End-of-chapter review: the words looked up in this chapter, with their sentences. */
export function ChapterReview({ bookKey, chapter }: { bookKey: string; chapter: number }) {
  const [words, setWords] = useState<HpWord[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    setWords(null);
    setError(null);
  }, [bookKey, chapter]);

  const load = async () => {
    setLoading(true);
    setError(null);
    try {
      setWords((await api.hpReview(bookKey, chapter)).words);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setLoading(false);
    }
  };

  return (
    <aside className="hp-review" onPointerUp={(e) => e.stopPropagation()}>
      <div className="hp-review-head">
        <strong>本章生词回顾</strong>
        <button className="btn-text" disabled={loading} onClick={() => void load()}>
          {loading ? "加载中…" : words ? "刷新" : "看看本章查过的词"}
        </button>
      </div>
      {error && <p className="err small">{error}</p>}
      {words && words.length === 0 && <p className="muted small">这一章还没有查过词。</p>}
      {words && words.length > 0 && (
        <ul>
          {words.map((w) => (
            <li key={w.term}>
              <div className="hp-review-term">
                <strong>{w.term}</strong>
                <StatusChip status={w.status} />
              </div>
              {w.meaning && <div className="small">{w.meaning.split("\n")[0]}</div>}
              <div className="muted small hp-review-sentence">{w.sentence}</div>
            </li>
          ))}
        </ul>
      )}
    </aside>
  );
}
