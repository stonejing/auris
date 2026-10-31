import { useEffect, useMemo, useState } from "react";
import { api, type Book } from "./api";

type Filter = "all" | "zh" | "en" | "ja";

const LANG_CODES: Record<Exclude<Filter, "all">, string[]> = {
  zh: ["zho", "chi", "zh"],
  en: ["eng", "en"],
  ja: ["jpn", "ja"],
};

const FILTERS: { key: Filter; label: string }[] = [
  { key: "all", label: "全部" },
  { key: "zh", label: "中文" },
  { key: "en", label: "English" },
  { key: "ja", label: "日本語" },
];

export function percent(book: Book): number {
  const p = book.progress;
  if (!p || p.total <= 0) return 0;
  return Math.min(100, Math.round(((p.seq + 1) / p.total) * 100));
}

export function Library({ onOpen }: { onOpen: (id: number) => void }) {
  const [books, setBooks] = useState<Book[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [listenableOnly, setListenableOnly] = useState(true);

  useEffect(() => {
    api.books().then(setBooks, (e: Error) => setError(e.message));
  }, []);

  const recent = useMemo(
    () =>
      (books ?? [])
        .filter((b) => b.progress)
        .sort((a, b) => (b.progress!.updated_at > a.progress!.updated_at ? 1 : -1))
        .slice(0, 8),
    [books],
  );

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (books ?? []).filter((b) => {
      if (listenableOnly && !b.importable) return false;
      if (filter !== "all" && !b.languages.some((l) => LANG_CODES[filter].includes(l))) return false;
      if (!q) return true;
      return [b.title, ...b.authors, ...b.tags, b.series ?? ""].some((s) => s.toLowerCase().includes(q));
    });
  }, [books, query, filter, listenableOnly]);

  if (error) return <div className="center-note">无法读取书库：{error}</div>;
  if (!books) return <div className="center-note">正在读取书库…</div>;

  return (
    <div className="library">
      <header className="lib-header">
        <h1 className="brand">
          <img src="/favicon.svg" alt="" width={28} height={28} />
          Auris
        </h1>
        <input
          className="search"
          type="search"
          placeholder="搜索书名、作者、标签"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </header>

      {recent.length > 0 && !query && (
        <section>
          <h2 className="section-title">继续收听</h2>
          <div className="recent-row">
            {recent.map((b) => (
              <button key={b.id} className="recent-card" onClick={() => onOpen(b.id)}>
                <Cover book={b} />
                <div className="recent-meta">
                  <div className="book-title">{b.title}</div>
                  <div className="book-author">{b.authors.join("、")}</div>
                  <div className="bar">
                    <div style={{ width: `${percent(b)}%` }} />
                  </div>
                  <div className="muted small">{percent(b)}%</div>
                </div>
              </button>
            ))}
          </div>
        </section>
      )}

      <section>
        <div className="toolbar">
          <div className="chips" role="tablist">
            {FILTERS.map((f) => (
              <button
                key={f.key}
                role="tab"
                aria-selected={filter === f.key}
                className={filter === f.key ? "chip on" : "chip"}
                onClick={() => setFilter(f.key)}
              >
                {f.label}
              </button>
            ))}
          </div>
          <label className="check">
            <input type="checkbox" checked={listenableOnly} onChange={(e) => setListenableOnly(e.target.checked)} />
            只看可听的
          </label>
          <span className="muted small">{shown.length} 本</span>
        </div>
        <div className="grid">
          {shown.map((b) => (
            <button
              key={b.id}
              className={b.importable ? "book" : "book disabled"}
              onClick={() => b.importable && onOpen(b.id)}
              title={b.importable ? b.title : `暂不支持：${b.formats.join(", ")}`}
            >
              <div className="cover-wrap">
                <Cover book={b} />
                {b.progress && (
                  <div className="bar overlay">
                    <div style={{ width: `${percent(b)}%` }} />
                  </div>
                )}
              </div>
              <div className="book-title">{b.title}</div>
              <div className="book-author">{b.authors.join("、")}</div>
            </button>
          ))}
        </div>
      </section>
    </div>
  );
}

export function Cover({ book, size }: { book: Pick<Book, "id" | "title" | "has_cover">; size?: "small" }) {
  const cls = size === "small" ? "cover small" : "cover";
  if (!book.has_cover) {
    return (
      <div className={`${cls} placeholder`}>
        <span>{book.title.slice(0, 12)}</span>
      </div>
    );
  }
  return <img className={cls} src={api.coverUrl(book.id)} alt="" loading="lazy" />;
}
