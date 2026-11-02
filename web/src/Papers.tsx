import { useEffect, useMemo, useState } from "react";
import { api, serverDown, type Paper } from "./api";
import { Icon } from "./icons";

type Sort = "read" | "added" | "year" | "title";

const SORTS: { key: Sort; label: string }[] = [
  { key: "read", label: "最近阅读" },
  { key: "added", label: "最近添加" },
  { key: "year", label: "年份" },
  { key: "title", label: "标题" },
];

const PREFS_KEY = "auris.papers";

interface Prefs {
  collection: string;
  sort: Sort;
}

function loadPrefs(): Prefs {
  const fallback: Prefs = { collection: "", sort: "read" };
  try {
    return { ...fallback, ...(JSON.parse(localStorage.getItem(PREFS_KEY) ?? "{}") as Partial<Prefs>) };
  } catch {
    return fallback;
  }
}

function sortPapers(papers: Paper[], sort: Sort): Paper[] {
  const out = [...papers];
  switch (sort) {
    case "read":
      // Papers read come first, most recent first; the rest by when they were added.
      return out.sort((a, b) => (b.read_at ?? "").localeCompare(a.read_at ?? "") || b.added.localeCompare(a.added));
    case "year":
      return out.sort((a, b) => (b.year ?? "").localeCompare(a.year ?? ""));
    case "title":
      return out.sort((a, b) => a.title.localeCompare(b.title));
    default:
      return out.sort((a, b) => b.added.localeCompare(a.added));
  }
}

const LOAD_RETRY_MS = 2000;

/** The PDFs in Zotero. */
export function Papers({ onOpen, onBack }: { onOpen: (key: string) => void; onBack: () => void }) {
  const [papers, setPapers] = useState<Paper[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [prefs, setPrefs] = useState(loadPrefs);

  useEffect(() => {
    let timer = 0;
    let cancelled = false;
    const load = () =>
      api.papers().then(
        (p) => {
          if (cancelled) return;
          setError(null);
          setPapers(p);
        },
        (e: Error) => {
          if (cancelled) return;
          const retry = serverDown(e);
          setError(retry ? `${e.message}（正在重试…）` : e.message);
          if (retry) timer = window.setTimeout(load, LOAD_RETRY_MS);
        },
      );
    void load();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, []);

  useEffect(() => {
    try {
      localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
    } catch {
      // Storage unavailable; preferences just won't persist.
    }
  }, [prefs]);

  const collections = useMemo(() => {
    const m = new Map<string, number>();
    for (const p of papers ?? []) for (const c of p.collections) m.set(c, (m.get(c) ?? 0) + 1);
    return [...m.entries()].sort((a, b) => a[0].localeCompare(b[0]));
  }, [papers]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = (papers ?? []).filter(
      (p) =>
        (!prefs.collection || p.collections.includes(prefs.collection)) &&
        (!q || [p.title, ...p.authors, p.venue ?? "", p.year ?? ""].some((s) => s.toLowerCase().includes(q))),
    );
    return sortPapers(list, prefs.sort);
  }, [papers, query, prefs]);

  return (
    <div className="library papers">
      <header className="lib-header">
        <button className="icon-btn" onClick={onBack} aria-label="返回书库" title="返回书库">
          <Icon name="back" />
        </button>
        <h1 className="lib-title">论文</h1>
        <input className="search" type="search" placeholder="搜索标题、作者、期刊" value={query} onChange={(e) => setQuery(e.target.value)} />
      </header>

      {error ? (
        <div className="center-note">无法读取 Zotero：{error}</div>
      ) : !papers ? (
        <div className="center-note">正在读取 Zotero…</div>
      ) : (
        <section>
          <div className="toolbar">
            <span className="muted small">{shown.length} 篇 · 来自 Zotero</span>
            {collections.length > 0 && (
              <label className="sort">
                分类
                <select value={prefs.collection} onChange={(e) => setPrefs((p) => ({ ...p, collection: e.target.value }))}>
                  <option value="">全部</option>
                  {collections.map(([c, n]) => (
                    <option key={c} value={c}>
                      {c}（{n}）
                    </option>
                  ))}
                </select>
              </label>
            )}
            <label className="sort">
              排序
              <select value={prefs.sort} onChange={(e) => setPrefs((p) => ({ ...p, sort: e.target.value as Sort }))}>
                {SORTS.map((s) => (
                  <option key={s.key} value={s.key}>
                    {s.label}
                  </option>
                ))}
              </select>
            </label>
          </div>
          {shown.length === 0 ? (
            <div className="center-note">这里还没有论文</div>
          ) : (
            <ul className="paper-list">
              {shown.map((p) => (
                <li key={p.key}>
                  <button className="paper-row" onClick={() => onOpen(p.key)}>
                    <div className="paper-title">{p.title}</div>
                    <div className="muted small paper-meta">
                      {[p.authors.slice(0, 4).join(", ") + (p.authors.length > 4 ? " 等" : ""), p.venue, p.year].filter(Boolean).join(" · ")}
                    </div>
                    <div className="paper-tags small">
                      {p.collections.map((c) => (
                        <span key={c} className="paper-tag">
                          {c}
                        </span>
                      ))}
                      {p.page && <span className="paper-read">读到第 {p.page} 页</span>}
                    </div>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>
      )}
    </div>
  );
}
