import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { GlobalWorkerOptions, TextLayer, getDocument, type PDFDocumentProxy } from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import { api, type HpStatus, type PaperDetail, type PaperNote, type PaperWord, type SettingsView, type Translation } from "./api";
import { LookupCard, marksEnabled, normalize, singleWord, wordAt } from "./HappyPath";
import { Icon } from "./icons";
import { NoteEditor, TranslationCard } from "./Player";
import { type LayerIndex, clean, findQuote, indexLayer, offsetOf, rangeOf, sentenceAround, wordsIn } from "./pdftext";

GlobalWorkerOptions.workerSrc = workerUrl;

/** What a tap on a word or a finished selection is about. */
interface Popup {
  kind: "word" | "selection";
  page: number;
  /** The selected text, or the sentence around the tapped word. */
  text: string;
  /** The sentence the word or selection is in, for context. */
  sentence: string;
  /** An English word to look up in Happy Path. */
  word?: string;
  wordRange?: Range;
  x: number;
  top: number;
  bottom: number;
}

interface Editing {
  page: number;
  quote: string;
  note?: PaperNote;
  draft?: string;
}

interface Translating {
  popup: Popup;
  result: Translation | null;
  error: string | null;
}

const ZOOM_KEY = "auris.paperZoom";
const ZOOMS = [0.6, 0.75, 0.9, 1, 1.15, 1.3, 1.5, 1.75, 2];
/** Gap between pages and around them, in px. */
const GAP = 16;

function loadZoom(): number {
  try {
    const z = Number(localStorage.getItem(ZOOM_KEY));
    return ZOOMS.includes(z) ? z : 1;
  } catch {
    return 1;
  }
}

/** A rounded mark under the text of a page, in px from the page's corner. */
interface Box {
  kind: "unseen" | "learning" | "note" | "pick";
  left: number;
  top: number;
  width: number;
  height: number;
}

const MARK_KINDS: Record<string, Box["kind"]> = { unseen: "unseen", new: "learning", learning: "learning" };

export function PaperReader({
  paperKey,
  settings,
  onBack,
}: {
  paperKey: string;
  settings: SettingsView | null;
  onBack: () => void;
}) {
  const [paper, setPaper] = useState<PaperDetail | null>(null);
  const [doc, setDoc] = useState<PDFDocumentProxy | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** Page sizes at scale 1, in PDF points. */
  const [sizes, setSizes] = useState<{ w: number; h: number }[]>([]);
  const [width, setWidth] = useState(0);
  const [zoom, setZoom] = useState(loadZoom);
  const [page, setPage] = useState(1);
  const [sideOpen, setSideOpen] = useState(() => window.innerWidth > 900);
  const [side, setSide] = useState<"notes" | "words">("notes");
  const [notes, setNotes] = useState<PaperNote[]>([]);
  const [words, setWords] = useState<PaperWord[]>([]);
  const [hpEnabled, setHpEnabled] = useState(false);
  const [marks, setMarks] = useState<Map<string, HpStatus>>(new Map());
  const [marksState, setMarksState] = useState<"off" | "loading" | "on" | "error">("off");
  const [popup, setPopup] = useState<Popup | null>(null);
  const [lookingUp, setLookingUp] = useState<Popup | null>(null);
  const [translating, setTranslating] = useState<Translating | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  /** Text layers on screen, by page; bumped `layersVersion` when one is added. */
  const layers = useRef(new Map<number, { el: HTMLElement; index: LayerIndex }>());
  const [layersVersion, setLayersVersion] = useState(0);
  const scrollRef = useRef<HTMLDivElement>(null);
  const restored = useRef(false);

  // Paper, file, notes and words.
  useEffect(() => {
    let live = true;
    restored.current = false;
    layers.current.clear();
    api.paper(paperKey).then(
      (p) => {
        if (!live) return;
        setPaper(p);
        setPage(p.page ?? 1);
      },
      (e: Error) => live && setError(e.message),
    );
    const task = getDocument({ url: api.paperPdfUrl(paperKey) });
    task.promise.then(
      async (d) => {
        const all = await Promise.all(
          Array.from({ length: d.numPages }, async (_, i) => {
            const vp = (await d.getPage(i + 1)).getViewport({ scale: 1 });
            return { w: vp.width, h: vp.height };
          }),
        );
        if (!live) return;
        setSizes(all);
        setDoc(d);
      },
      (e: Error) => live && setError(`打不开这个 PDF：${e.message}`),
    );
    api.paperNotes(paperKey).then((n) => live && setNotes(n), () => undefined);
    api.paperWords(paperKey).then((w) => live && setWords(w), () => undefined);
    api.hpStatus().then((s) => live && setHpEnabled(s.configured), () => undefined);
    return () => {
      live = false;
      void task.destroy();
    };
  }, [paperKey]);

  // The width pages are fitted to.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, [doc]);

  const scale = useMemo(() => {
    const widest = Math.max(...sizes.map((s) => s.w), 1);
    const fit = Math.min(1.8, Math.max(0.5, (width - GAP * 2) / widest));
    return Math.round(fit * zoom * 100) / 100;
  }, [sizes, width, zoom]);

  useEffect(() => {
    try {
      localStorage.setItem(ZOOM_KEY, String(zoom));
    } catch {
      // Storage unavailable; zoom just won't stick.
    }
  }, [zoom]);

  const goToPage = useCallback((n: number, smooth = false) => {
    const el = scrollRef.current?.querySelector<HTMLElement>(`[data-page="${n}"]`);
    if (el && scrollRef.current) scrollRef.current.scrollTo({ top: el.offsetTop - GAP, behavior: smooth ? "smooth" : "auto" });
  }, []);

  // Back to the page last read, once the pages are laid out.
  useEffect(() => {
    if (restored.current || !paper || !doc || width === 0) return;
    restored.current = true;
    if (paper.page && paper.page > 1) requestAnimationFrame(() => goToPage(paper.page!));
  }, [paper, doc, width, goToPage]);

  // Keep the page in view at the same place when zooming.
  const zoomTo = (z: number) => {
    const keep = page;
    setZoom(z);
    requestAnimationFrame(() => goToPage(keep));
  };

  // The page being read: the one across the upper third of the view.
  const onScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const probe = el.scrollTop + el.clientHeight / 3;
    let current = 1;
    for (const p of el.querySelectorAll<HTMLElement>("[data-page]")) {
      if (p.offsetTop <= probe) current = Number(p.dataset.page);
      else break;
    }
    setPage(current);
  };

  // Remember the page, a moment after it settles.
  useEffect(() => {
    if (!restored.current) return;
    const id = window.setTimeout(() => api.savePaperPage(paperKey, page).catch(() => undefined), 800);
    return () => window.clearTimeout(id);
  }, [paperKey, page]);

  // Ask Happy Path which words of the whole paper are not learned yet.
  useEffect(() => {
    setMarks(new Map());
    if (!doc || !hpEnabled || !marksEnabled()) {
      setMarksState("off");
      return;
    }
    let live = true;
    setMarksState("loading");
    (async () => {
      const parts: string[] = [];
      for (let i = 1; i <= doc.numPages; i++) {
        const content = await (await doc.getPage(i)).getTextContent();
        for (const item of content.items) {
          if ("str" in item) parts.push(item.str + (item.hasEOL ? "\n" : ""));
        }
        parts.push("\n");
      }
      return api.paperMarks(paperKey, clean(parts.join("")));
    })().then(
      (r) => {
        if (!live) return;
        setMarks(new Map(Object.entries(r.marks)));
        setMarksState("on");
      },
      (e: Error) => {
        if (!live) return;
        setMarksState("error");
        setToast(`生词标记失败：${e.message}`);
      },
    );
    return () => {
      live = false;
    };
  }, [doc, hpEnabled, paperKey]);

  const onLayer = useCallback((n: number, el: HTMLElement | null) => {
    if (el) layers.current.set(n, { el, index: indexLayer(el) });
    else layers.current.delete(n);
    setLayersVersion((v) => v + 1);
  }, []);

  // Marked words, noted passages and the picked word, as rounded boxes drawn under each page's text.
  const picked = lookingUp ?? popup;
  const [boxes, setBoxes] = useState<Map<number, Box[]>>(new Map());
  useEffect(() => {
    const out = new Map<number, Box[]>();
    for (const [n, { el, index }] of layers.current) {
      const origin = el.getBoundingClientRect();
      const list: Box[] = [];
      const add = (kind: Box["kind"], r: Range | null | undefined) => {
        for (const c of r?.getClientRects() ?? []) {
          if (c.width < 1 || c.height < 1) continue;
          list.push({ kind, left: c.left - origin.left, top: c.top - origin.top, width: c.width, height: c.height });
        }
      };
      for (const note of notes) {
        if (note.page !== n) continue;
        const at = findQuote(index, note.quote);
        if (at) add("note", rangeOf(index, at.from, at.to));
      }
      if (marks.size > 0) {
        for (const w of wordsIn(index)) {
          const kind = MARK_KINDS[marks.get(normalize(w.word)) ?? ""];
          if (kind) add(kind, rangeOf(index, w.from, w.to));
        }
      }
      if (picked?.page === n && picked.wordRange) add("pick", picked.wordRange);
      if (list.length) out.set(n, list);
    }
    setBoxes(out);
  }, [marks, notes, layersVersion, picked]);

  useEffect(() => {
    if (!toast) return;
    const id = window.setTimeout(() => setToast(null), 2400);
    return () => window.clearTimeout(id);
  }, [toast]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      setPopup(null);
      setTranslating(null);
      setLookingUp(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  /** The page and text layer a DOM node is on. */
  const layerOf = (node: Node) => {
    const el = (node instanceof Element ? node : node.parentElement)?.closest<HTMLElement>("[data-page]");
    const n = el ? Number(el.dataset.page) : 0;
    return n ? { n, layer: layers.current.get(n) } : null;
  };

  const onPointerUp = (e: React.PointerEvent) => {
    const { clientX, clientY } = e;
    const target = e.target as Element;
    window.setTimeout(() => {
      const sel = window.getSelection();
      const text = sel && !sel.isCollapsed ? sel.toString().trim() : "";
      if (sel && text) {
        const range = sel.getRangeAt(0);
        const at = layerOf(range.startContainer);
        if (!at) return;
        const from = at.layer ? offsetOf(at.layer.index, range.startContainer, range.startOffset) : null;
        const to = at.layer ? offsetOf(at.layer.index, range.endContainer, range.endOffset) : null;
        const sentence = at.layer && from !== null ? sentenceAround(at.layer.index.text, from, to ?? from) : clean(text);
        const r = range.getBoundingClientRect();
        const cleaned = clean(text);
        setPopup({
          kind: "selection",
          page: at.n,
          text: cleaned,
          sentence,
          word: singleWord(cleaned, "en") ?? undefined,
          x: r.left + r.width / 2,
          top: r.top,
          bottom: r.bottom,
        });
        return;
      }
      if (!target.closest(".textLayer")) return setPopup(null);
      const hit = wordAt(clientX, clientY);
      const at = hit && layerOf(hit.range.startContainer);
      if (!hit || !at?.layer) return setPopup(null);
      const from = offsetOf(at.layer.index, hit.range.startContainer, hit.range.startOffset) ?? 0;
      const r = hit.range.getBoundingClientRect();
      setPopup((cur) =>
        // A second tap on the same word closes the menu.
        cur?.kind === "word" && cur.word === hit.word && cur.page === at.n && Math.abs(cur.top - (r.top - 4)) < 1
          ? null
          : {
              kind: "word",
              page: at.n,
              text: sentenceAround(at.layer!.index.text, from, from + hit.word.length),
              sentence: sentenceAround(at.layer!.index.text, from, from + hit.word.length),
              word: hit.word,
              wordRange: hit.range,
              x: r.left + r.width / 2,
              top: r.top - 4,
              bottom: r.bottom + 4,
            },
      );
    }, 0);
  };

  const translate = (p: Popup, text: string) => {
    setPopup(null);
    setLookingUp(null);
    const q = { ...p, text };
    setTranslating({ popup: q, result: null, error: null });
    api.translate({ text, context: p.sentence }).then(
      (result) => setTranslating((t) => (t?.popup === q ? { ...t, result } : t)),
      (e: Error) => setTranslating((t) => (t?.popup === q ? { ...t, error: e.message } : t)),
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

  const synced = paper?.obsidian_file ? " · 已同步到 Obsidian" : "";

  const saveNote = async (text: string) => {
    if (!editing) return;
    try {
      if (editing.note) {
        const id = editing.note.id;
        await api.updatePaperNote(id, text);
        setNotes((ns) => ns.map((n) => (n.id === id ? { ...n, note: text } : n)));
      } else {
        const created = await api.addPaperNote(paperKey, { page: editing.page, quote: editing.quote, note: text });
        setNotes((ns) => [...ns, created].sort((a, b) => a.page - b.page || a.id - b.id));
      }
      setEditing(null);
      window.getSelection()?.removeAllRanges();
      setToast(`笔记已保存${synced}`);
    } catch (e) {
      setToast(e instanceof Error ? e.message : "保存失败");
    }
  };

  const deleteNote = async (n: PaperNote) => {
    try {
      await api.deletePaperNote(n.id);
      setNotes((ns) => ns.filter((x) => x.id !== n.id));
      setEditing(null);
    } catch (e) {
      setToast(e instanceof Error ? e.message : "删除失败");
    }
  };

  const markKnown = async (p: Popup): Promise<boolean> => {
    try {
      const r = await api.paperKnown(paperKey, { page: p.page, term: p.word!, sentence: p.sentence, known: true });
      setMarks((m) => {
        const next = new Map(m);
        next.delete(normalize(p.word!));
        next.delete(normalize(r.lemma));
        return next;
      });
      setToast(`已标为认识「${p.word}」`);
      return true;
    } catch (e) {
      setToast((e as Error).message);
      return false;
    }
  };

  const removeWord = async (w: PaperWord) => {
    try {
      await api.deletePaperWord(paperKey, w.term);
      setWords((ws) => ws.filter((x) => x.term !== w.term));
    } catch (e) {
      setToast((e as Error).message);
    }
  };

  const openInObsidian = async () => {
    try {
      const { path } = await api.exportPaper(paperKey);
      window.location.href = `obsidian://open?path=${encodeURIComponent(path)}`;
    } catch (e) {
      setToast((e as Error).message);
    }
  };

  const goToEntry = (n: number) => {
    goToPage(n, true);
    if (window.innerWidth <= 900) setSideOpen(false);
  };

  if (error) {
    return (
      <div className="center-note">
        <p>{error}</p>
        <button className="btn" onClick={onBack}>
          返回论文列表
        </button>
      </div>
    );
  }

  const zoomIdx = ZOOMS.indexOf(zoom);
  const canTranslate = settings?.translate ?? false;

  return (
    <div className={sideOpen ? "player paper-reader toc-open" : "player paper-reader"}>
      <header className="player-top">
        <button className="icon-btn" onClick={onBack} title="返回论文列表" aria-label="返回论文列表">
          <Icon name="back" />
        </button>
        <button className="icon-btn" onClick={() => setSideOpen(!sideOpen)} title="笔记与生词" aria-label="笔记与生词">
          <Icon name="list" />
        </button>
        <div className="top-title">
          <div className="book-title">{paper?.title ?? "…"}</div>
          <div className="muted small">
            {[paper?.authors.slice(0, 3).join(", ") + ((paper?.authors.length ?? 0) > 3 ? " 等" : ""), paper?.year].filter(Boolean).join(" · ")}
          </div>
        </div>
        <div className="paper-tools">
          <span className={`marks-state marks-${marksState}`} title="Happy Path 生词标记">
            {marksState === "loading" ? "标记生词…" : marksState === "on" ? `生词 ${marks.size}` : marksState === "error" ? "标记失败" : ""}
          </span>
          <span className="muted small page-no">
            {page} / {sizes.length || "…"}
          </span>
          <button className="icon-btn small" disabled={zoomIdx <= 0} onClick={() => zoomTo(ZOOMS[zoomIdx - 1])} aria-label="缩小">
            −
          </button>
          <button className="btn-text small zoom-value" onClick={() => zoomTo(1)} title="适合宽度">
            {Math.round(zoom * 100)}%
          </button>
          <button className="icon-btn small" disabled={zoomIdx >= ZOOMS.length - 1} onClick={() => zoomTo(ZOOMS[zoomIdx + 1])} aria-label="放大">
            +
          </button>
          {paper?.obsidian_file && (
            <button className="btn-text small" onClick={() => void openInObsidian()} title={paper.obsidian_file}>
              Obsidian
            </button>
          )}
        </div>
      </header>

      <aside className="toc" aria-label="笔记与生词">
        <div className="side-tabs" role="tablist">
          <button role="tab" aria-selected={side === "notes"} className={side === "notes" ? "on" : ""} onClick={() => setSide("notes")}>
            笔记{notes.length > 0 && <span className="side-count"> {notes.length}</span>}
          </button>
          <button role="tab" aria-selected={side === "words"} className={side === "words" ? "on" : ""} onClick={() => setSide("words")}>
            生词{words.length > 0 && <span className="side-count"> {words.length}</span>}
          </button>
        </div>
        <div className="toc-scroll">
          {side === "notes" ? (
            notes.length === 0 ? (
              <p className="muted small side-empty">选中一段文字，选“记笔记”。笔记会写进 Obsidian。</p>
            ) : (
              notes.map((n) => (
                <div key={n.id} className="note-item">
                  <button className="note-quote" onClick={() => goToEntry(n.page)} title="跳到原文">
                    {n.quote}
                  </button>
                  {n.note && <div className="note-text">{n.note}</div>}
                  <div className="note-meta muted small">
                    <span>第 {n.page} 页</span>
                    <button onClick={() => setEditing({ page: n.page, quote: n.quote, note: n })}>编辑</button>
                  </div>
                </div>
              ))
            )
          ) : words.length === 0 ? (
            <p className="muted small side-empty">点一个词，选“查词”。查过的词会加入 Happy Path 的复习，也会写进 Obsidian。</p>
          ) : (
            words.map((w) => (
              <div key={w.term} className="note-item word-item">
                <div className="word-head">
                  <strong>{w.term}</strong>
                  <span className="muted small grow">{w.meaning}</span>
                </div>
                <button className="word-sentence muted small" onClick={() => goToEntry(w.page)} title="跳到原文">
                  {w.sentence}
                </button>
                <div className="note-meta muted small">
                  <span>第 {w.page} 页</span>
                  <button onClick={() => void removeWord(w)}>移除</button>
                </div>
              </div>
            ))
          )}
        </div>
      </aside>

      <main className="reader pdf-scroll" ref={scrollRef} onScroll={onScroll} onWheel={() => setPopup(null)}>
        {!doc || sizes.length === 0 ? (
          <div className="center-note">正在打开 PDF…</div>
        ) : (
          <div className="pdf-pages" onPointerUp={onPointerUp}>
            {sizes.map((s, i) => (
              <PdfPage key={i + 1} doc={doc} n={i + 1} size={s} scale={scale} root={scrollRef} boxes={boxes.get(i + 1)} onLayer={onLayer} />
            ))}
          </div>
        )}
      </main>

      {popup && (
        <PaperMenu
          popup={popup}
          lookupWord={hpEnabled ? popup.word : undefined}
          knownWord={hpEnabled && popup.word && marks.has(normalize(popup.word)) ? popup.word : undefined}
          canTranslate={canTranslate}
          onLookup={() => {
            setLookingUp(popup);
            setPopup(null);
            window.getSelection()?.removeAllRanges();
          }}
          onKnown={() => {
            const p = popup;
            setPopup(null);
            window.getSelection()?.removeAllRanges();
            void markKnown(p);
          }}
          onTranslate={() => translate(popup, popup.kind === "word" ? popup.sentence : popup.text)}
          onNote={() => {
            setEditing({ page: popup.page, quote: popup.kind === "word" ? popup.sentence : popup.text });
            setPopup(null);
          }}
          onCopy={() => void copy(popup.kind === "word" ? popup.word ?? popup.text : popup.text)}
        />
      )}

      {lookingUp?.word && (
        <LookupCard
          lookup={() =>
            api.paperLookup(paperKey, { page: lookingUp.page, term: lookingUp.word!, sentence: lookingUp.sentence }).then((r) => {
              api.paperWords(paperKey).then(setWords, () => undefined);
              return r;
            })
          }
          term={lookingUp.word}
          anchor={lookingUp}
          canExplain={canTranslate}
          onExplain={() => translate(lookingUp, lookingUp.word!)}
          onKnown={() => markKnown(lookingUp)}
          onClose={() => setLookingUp(null)}
        />
      )}

      {translating && (
        <TranslationCard
          t={translating}
          onClose={() => setTranslating(null)}
          onCopy={(text) => void copy(text)}
          onSaveNote={(draft) => {
            const p = translating.popup;
            setEditing({ page: p.page, quote: p.kind === "word" ? p.sentence : p.text, draft });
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
    </div>
  );
}

/** One page: a placeholder of the right size, drawn (canvas and text layer) once it comes near the view. */
function PdfPage({
  doc,
  n,
  size,
  scale,
  root,
  boxes,
  onLayer,
}: {
  doc: PDFDocumentProxy;
  n: number;
  size: { w: number; h: number };
  scale: number;
  root: React.RefObject<HTMLDivElement | null>;
  boxes: Box[] | undefined;
  onLayer: (n: number, layer: HTMLElement | null) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const layerRef = useRef<HTMLDivElement>(null);
  const [near, setNear] = useState(false);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const io = new IntersectionObserver(([e]) => e.isIntersecting && setNear(true), { root: root.current, rootMargin: "150% 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, [root]);

  useEffect(() => {
    if (!near) return;
    let cancelled = false;
    let renderTask: { cancel: () => void } | null = null;
    let textLayer: TextLayer | null = null;
    (async () => {
      const page = await doc.getPage(n);
      if (cancelled) return;
      const viewport = page.getViewport({ scale });
      const canvas = canvasRef.current!;
      const layer = layerRef.current!;
      const dpr = window.devicePixelRatio || 1;
      canvas.width = Math.floor(viewport.width * dpr);
      canvas.height = Math.floor(viewport.height * dpr);
      const task = page.render({ canvas, viewport, transform: dpr === 1 ? undefined : [dpr, 0, 0, dpr, 0, 0] });
      renderTask = task;
      layer.replaceChildren();
      onLayer(n, null);
      textLayer = new TextLayer({ textContentSource: page.streamTextContent(), container: layer, viewport });
      await textLayer.render();
      if (cancelled) return;
      onLayer(n, layer);
      await task.promise;
    })().catch((e: Error) => {
      if (!cancelled && e.name !== "RenderingCancelledException") console.warn(`page ${n}:`, e);
    });
    return () => {
      cancelled = true;
      renderTask?.cancel();
      textLayer?.cancel();
    };
  }, [near, doc, n, scale, onLayer]);

  useEffect(() => () => onLayer(n, null), [n, onLayer]);

  const w = Math.floor(size.w * scale);
  const h = Math.floor(size.h * scale);
  return (
    <div ref={ref} className="pdf-page" data-page={n} style={{ width: w, height: h, ["--total-scale-factor" as string]: scale }}>
      <canvas ref={canvasRef} style={{ width: w, height: h }} />
      <div className="mark-layer" aria-hidden>
        {boxes?.map((b, i) => (
          <span key={i} className={`mk mk-${b.kind}`} style={{ left: b.left, top: b.top, width: b.width, height: b.height }} />
        ))}
      </div>
      <div ref={layerRef} className="textLayer" />
    </div>
  );
}

function PaperMenu({
  popup,
  lookupWord,
  knownWord,
  canTranslate,
  onLookup,
  onKnown,
  onTranslate,
  onNote,
  onCopy,
}: {
  popup: Popup;
  lookupWord?: string;
  knownWord?: string;
  canTranslate: boolean;
  onLookup: () => void;
  onKnown: () => void;
  onTranslate: () => void;
  onNote: () => void;
  onCopy: () => void;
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
    <div ref={ref} className="action-menu" role="menu" style={{ left: pos.left, top: pos.top }} onPointerUp={(e) => e.stopPropagation()}>
      {lookupWord && (
        <button role="menuitem" onClick={onLookup}>
          <Icon name="book" /> 查词「{lookupWord}」
        </button>
      )}
      {knownWord && (
        <button role="menuitem" onClick={onKnown}>
          <Icon name="check" /> 我认识
        </button>
      )}
      {canTranslate && (
        <button role="menuitem" onClick={onTranslate}>
          <Icon name="translate" /> {popup.kind === "word" ? "翻译这句" : "翻译"}
        </button>
      )}
      <button role="menuitem" onClick={onNote}>
        <Icon name="note" /> {popup.kind === "word" ? "这句记笔记" : "记笔记"}
      </button>
      <button role="menuitem" onClick={onCopy}>
        <Icon name="copy" /> 复制
      </button>
    </div>
  );
}
