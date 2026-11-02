/**
 * Text on a PDF page as pdf.js lays it out: one absolutely placed `<span>` per
 * text run, `<br>` at line ends. These helpers read that layer as one string
 * and map positions in the string back to DOM ranges.
 */

/** A page's text layer as one string, and where each text node starts in it. */
export interface LayerIndex {
  text: string;
  nodes: { node: Text; start: number }[];
}

export function indexLayer(layer: HTMLElement): LayerIndex {
  const walker = document.createTreeWalker(layer, NodeFilter.SHOW_TEXT);
  const nodes: LayerIndex["nodes"] = [];
  let text = "";
  let prev: DOMRect | null = null;
  for (let n = walker.nextNode() as Text | null; n; n = walker.nextNode() as Text | null) {
    const s = n.data;
    if (!s) continue;
    const rect = n.parentElement!.getBoundingClientRect();
    // A blank stretch before this run, or a jump up to the next column, ends a
    // paragraph; otherwise a <br> after the last run (pdf.js's line end) ends a line.
    // Runs with no height say nothing about layout.
    const para = prev !== null && rect.height > 0 && (rect.top - prev.bottom > prev.height * 0.6 || rect.bottom < prev.top);
    if (para) text += "\n\n";
    else if (nodes.length > 0 && endsLine(nodes[nodes.length - 1].node)) text += "\n";
    if (rect.height > 0) prev = rect;
    nodes.push({ node: n, start: text.length });
    text += s;
  }
  return { text, nodes };
}

function endsLine(n: Text): boolean {
  let el: Node | null = n.parentElement;
  while (el && el.nextSibling === null && el.parentElement && !el.parentElement.classList.contains("textLayer")) el = el.parentElement;
  return el?.nextSibling?.nodeName === "BR";
}

/** Where a DOM position (a text node and an offset in it) is in the index's string. */
export function offsetOf(index: LayerIndex, node: Node, offset: number): number | null {
  const hit = index.nodes.find((x) => x.node === node);
  return hit ? hit.start + offset : null;
}

function locate(index: LayerIndex, at: number): { node: Text; offset: number } | null {
  let lo = 0;
  let hi = index.nodes.length - 1;
  if (hi < 0) return null;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (index.nodes[mid].start <= at) lo = mid;
    else hi = mid - 1;
  }
  const { node, start } = index.nodes[lo];
  return { node, offset: Math.max(0, Math.min(node.data.length, at - start)) };
}

/** A DOM range over characters `from..to` of the index's string. */
export function rangeOf(index: LayerIndex, from: number, to: number): Range | null {
  const a = locate(index, from);
  const b = locate(index, Math.max(from, to - 1));
  if (!a || !b) return null;
  const range = document.createRange();
  range.setStart(a.node, a.offset);
  range.setEnd(b.node, Math.min(b.node.data.length, b.offset + 1));
  return range;
}

/** Joins words hyphenated across lines and folds whitespace, for sending text anywhere. */
export function clean(s: string): string {
  return s.replace(/([A-Za-z])-\n([a-z])/g, "$1$2").replace(/\s+/g, " ").trim();
}

/** Abbreviations whose period does not end a sentence. */
const ABBREV = /(?:\b(?:e\.g|i\.e|et al|etc|vs|cf|Fig|Figs|Eq|Eqs|Sec|Tab|No|Ref|Refs|resp|approx|Dr|Mr|Ms)|\b[A-Z])\.$/;

/** The sentence containing `from..to` of `text`, cleaned; at most ~600 characters. */
export function sentenceAround(text: string, from: number, to: number = from): string {
  const isEnd = (i: number) => {
    // A paragraph break (see `indexLayer`).
    if (text[i] === "\n" && text[i - 1] === "\n") return true;
    if (!/[.!?]/.test(text[i])) return false;
    if (i + 1 < text.length && !/\s/.test(text[i + 1])) return false;
    return !ABBREV.test(text.slice(Math.max(0, i - 8), i + 1));
  };
  let a = from;
  while (a > 0 && from - a < 400 && !isEnd(a - 1)) a--;
  let b = to;
  while (b < text.length && b - to < 400 && !isEnd(b)) b++;
  return clean(text.slice(a, Math.min(text.length, b + 1)));
}

const WORD = /[A-Za-z][A-Za-z'’]*(?:-\n?[A-Za-z]+)*/g;

/** English words in the index's string, with where they are; a word broken across lines counts once. */
export function* wordsIn(index: LayerIndex): Generator<{ word: string; from: number; to: number }> {
  for (const m of index.text.matchAll(WORD)) {
    const at = m.index ?? 0;
    // "trans-\nlation" is "translation"; "end-to-end" stays as it is.
    const word = m[0].replace(/-\n/g, "");
    yield { word, from: at, to: at + m[0].length };
  }
}

/** Where `quote` starts and ends in the index's string, ignoring line breaks and spacing. */
export function findQuote(index: LayerIndex, quote: string): { from: number; to: number } | null {
  const fold = (s: string) => {
    const chars: string[] = [];
    const at: number[] = [];
    let space = false;
    for (let i = 0; i < s.length; i++) {
      if (/\s/.test(s[i])) {
        space = chars.length > 0;
        continue;
      }
      if (space) {
        chars.push(" ");
        at.push(i);
        space = false;
      }
      chars.push(s[i]);
      at.push(i);
    }
    return { s: chars.join(""), at };
  };
  const page = fold(index.text);
  const q = fold(clean(quote)).s;
  if (!q) return null;
  let i = page.s.indexOf(q);
  // Selections across lines may have kept or dropped a hyphen differently; try the opening words.
  let len = q.length;
  if (i < 0) {
    const head = q.slice(0, 40);
    i = page.s.indexOf(head);
    len = Math.min(q.length, page.s.length - i);
  }
  if (i < 0) return null;
  return { from: page.at[i], to: page.at[Math.min(page.at.length - 1, i + len - 1)] + 1 };
}
