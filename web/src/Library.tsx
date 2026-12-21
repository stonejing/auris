import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { api, asset, caps, serverDown, type Book, type Lang, type LibraryInfo } from "./api";
import { ListeningCard } from "./ListeningCard";
import { Icon } from "./icons";

/** Sidebar selection, encoded as `<group>:<key>` (e.g. `lang:zh`, `lib:main`, `series:牛津通识读本`). */
type Shelf = string;
type Sort = "added" | "listened" | "title" | "author";

const SORTS: { key: Sort; label: string }[] = [
  { key: "added", label: "最近添加" },
  { key: "listened", label: "最近收听" },
  { key: "title", label: "书名" },
  { key: "author", label: "作者" },
];

const LANG_LABEL: Record<Lang, string> = { zh: "中文", en: "English", ja: "日本語" };
const CALIBRE_LANG: Record<string, Lang> = { zho: "zh", chi: "zh", zh: "zh", eng: "en", en: "en", jpn: "ja", ja: "ja" };

/** Calibre's language, or a guess from the title for the many books without one. */
export function bookLang(b: Book): Lang {
  for (const l of b.languages) if (CALIBRE_LANG[l]) return CALIBRE_LANG[l];
  if (/[぀-ヿ]/.test(b.title)) return "ja";
  if (/[一-鿿]/.test(b.title)) return "zh";
  return "en";
}

export function percent(book: Book): number {
  const p = book.progress;
  if (!p || p.total <= 0) return 0;
  return Math.min(100, Math.round(((p.seq + 1) / p.total) * 100));
}

function status(b: Book): "none" | "listening" | "finished" {
  if (!b.progress) return "none";
  return b.progress.total > 0 && b.progress.seq + 1 >= b.progress.total ? "finished" : "listening";
}

function formatGroup(b: Book): "epub" | "none" {
  return b.importable ? "epub" : "none";
}

const RECENT_DAYS = 30;

function isRecent(b: Book): boolean {
  const t = Date.parse(b.added.replace(" ", "T"));
  return Number.isFinite(t) && Date.now() - t < RECENT_DAYS * 86_400_000;
}

/** Tags and series that are really download-site ads. */
function isJunkLabel(s: string): boolean {
  return s.length > 16 || /公众号|微信|电子书|免费|书屋|http|www\.|【|\d{6,}/i.test(s);
}

function matches(b: Book, shelf: Shelf): boolean {
  const [group, ...rest] = shelf.split(":");
  const key = rest.join(":");
  switch (group) {
    case "shelf":
      if (key === "listening") return status(b) === "listening";
      if (key === "finished") return status(b) === "finished";
      if (key === "recent") return isRecent(b);
      return true;
    case "lib":
      return b.lib === key;
    case "lang":
      return bookLang(b) === key;
    case "format":
      return formatGroup(b) === key;
    case "series":
      return b.series === key;
    case "author":
      return b.authors.includes(key);
    case "tag":
      return b.tags.includes(key);
    default:
      return true;
  }
}

function countBy(books: Book[], keys: (b: Book) => string[]): [string, number][] {
  const m = new Map<string, number>();
  for (const b of books) for (const k of keys(b)) m.set(k, (m.get(k) ?? 0) + 1);
  return [...m.entries()].filter(([k, n]) => n >= 2 && !isJunkLabel(k)).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], "zh-CN"));
}

const zhCollator = new Intl.Collator("zh-CN");

function sortBooks(books: Book[], sort: Sort): Book[] {
  const out = [...books];
  switch (sort) {
    case "title":
      return out.sort((a, b) => zhCollator.compare(a.title, b.title));
    case "author":
      return out.sort((a, b) => zhCollator.compare(a.authors[0] ?? "", b.authors[0] ?? ""));
    case "listened":
      return out.sort((a, b) => (b.progress?.updated_at ?? "").localeCompare(a.progress?.updated_at ?? ""));
    default:
      return out.sort((a, b) => b.added.localeCompare(a.added));
  }
}

const PREFS_KEY = "auris.library";

interface Prefs {
  shelf: Shelf;
  sort: Sort;
  listenableOnly: boolean;
}

function loadPrefs(): Prefs {
  const fallback: Prefs = { shelf: "shelf:all", sort: "added", listenableOnly: true };
  try {
    return { ...fallback, ...(JSON.parse(localStorage.getItem(PREFS_KEY) ?? "{}") as Partial<Prefs>) };
  } catch {
    return fallback;
  }
}

const LOAD_RETRY_MS = 2000;

export function Library({
  onOpen,
  onOpenSettings,
  onOpenPapers,
  onOpenQueue,
  onOpenVocab,
}: {
  onOpen: (key: string) => void;
  onOpenSettings: () => void;
  onOpenPapers: () => void;
  onOpenQueue: () => void;
  onOpenVocab: () => void;
}) {
  const [books, setBooks] = useState<Book[] | null>(null);
  const [libs, setLibs] = useState<LibraryInfo[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [prefs, setPrefs] = useState(loadPrefs);
  const [drawer, setDrawer] = useState(false);
  const [uploading, setUploading] = useState(false);
  const [uploadMsg, setUploadMsg] = useState<string | null>(null);
  const [dragOver, setDragOver] = useState(false);
  const fileInputRef = useRef<HTMLInputElement>(null);

  const reloadBooks = () => {
    api.books().then(
      (b) => {
        setError(null);
        setBooks(b);
        if (caps.desktop) api.libraries().then((v) => setLibs(v.libraries), () => undefined);
      },
      (e: Error) => setError(e.message),
    );
  };

  const handleUploadFiles = async (files: FileList | File[]) => {
    const epubs = [...files].filter((f) => f.name.toLowerCase().endsWith(".epub"));
    if (epubs.length === 0) {
      setUploadMsg("请选择 .epub 格式的电子书");
      window.setTimeout(() => setUploadMsg(null), 2500);
      return;
    }
    setUploading(true);
    let ok = 0;
    let lastErr = "";
    for (const f of epubs) {
      try {
        await api.uploadEpub(f);
        ok++;
      } catch (e) {
        lastErr = (e as Error).message;
      }
    }
    setUploading(false);
    reloadBooks();
    setUploadMsg(lastErr ? `已导入 ${ok} 本；部分失败：${lastErr}` : `已导入 ${ok} 本 EPUB`);
    window.setTimeout(() => setUploadMsg(null), 3000);
  };

  useEffect(() => {
    // The server may be restarting (a rebuild in development, a wake from sleep):
    // keep trying instead of leaving the error up until someone reloads.
    let timer = 0;
    let cancelled = false;
    const load = () => {
      api.books().then(
        (b) => {
          if (cancelled) return;
          setError(null);
          setBooks(b);
          if (caps.desktop) api.libraries().then((v) => !cancelled && setLibs(v.libraries), () => undefined);
        },
        (e: Error) => {
          if (cancelled) return;
          const retry = serverDown(e);
          setError(retry ? `${e.message}（正在重试…）` : e.message);
          if (retry) timer = window.setTimeout(load, LOAD_RETRY_MS);
        },
      );
    };
    load();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, []);

  // A library that was removed in settings no longer has a shelf.
  useEffect(() => {
    const [group, ...rest] = prefs.shelf.split(":");
    if (group === "lib" && libs.length > 0 && !libs.some((l) => l.id === rest.join(":"))) {
      setPrefs((p) => ({ ...p, shelf: "shelf:all" }));
    }
  }, [libs, prefs.shelf]);

  useEffect(() => {
    try {
      localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
    } catch {
      // Storage unavailable (private window); preferences just won't persist.
    }
  }, [prefs]);

  const update = (patch: Partial<Prefs>) => setPrefs((p) => ({ ...p, ...patch }));

  const pool = useMemo(
    () => (books ?? []).filter((b) => !prefs.listenableOnly || b.importable),
    [books, prefs.listenableOnly],
  );

  const recent = useMemo(
    () =>
      (books ?? [])
        .filter((b) => status(b) === "listening")
        .sort((a, b) => b.progress!.updated_at.localeCompare(a.progress!.updated_at))
        .slice(0, 8),
    [books],
  );

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = pool.filter((b) => {
      if (!matches(b, prefs.shelf)) return false;
      if (!q) return true;
      return [b.title, ...b.authors, ...b.tags, b.series ?? ""].some((s) => s.toLowerCase().includes(q));
    });
    return sortBooks(list, prefs.sort);
  }, [pool, query, prefs.shelf, prefs.sort]);

  if (error) return <div className="center-note">无法读取书库：{error}</div>;
  if (!books) return <div className="center-note">正在读取书库…</div>;
  if (books.length === 0 && !caps.desktop) {
    return (
      <div className="center-note">
        <p>云端书架还是空的。</p>
        <p className="muted small">在电脑上的 Auris 里登录云同步，听过的书、整本预生成的书和手动放上去的书会出现在这里。</p>
      </div>
    );
  }
  if (books.length === 0 && libs.every((l) => !l.ok)) {
    return (
      <div
        className="center-note"
        onDragOver={(e) => {
          e.preventDefault();
          setDragOver(true);
        }}
        onDragLeave={() => setDragOver(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDragOver(false);
          if (e.dataTransfer.files.length) void handleUploadFiles(e.dataTransfer.files);
        }}
      >
        <input
          ref={fileInputRef}
          type="file"
          accept=".epub"
          multiple
          hidden
          onChange={(e) => {
            if (e.target.files?.length) void handleUploadFiles(e.target.files);
            e.target.value = "";
          }}
        />
        <p>{libs.length === 0 ? "还没有添加书库，直接拖入 EPUB 即可开听" : "书库文件夹打不开（移动了，或所在的硬盘没有接上）"}</p>
        <div className="inline">
          <button className="btn" disabled={uploading} onClick={() => fileInputRef.current?.click()}>
            {uploading ? "导入中…" : "导入本地 EPUB"}
          </button>
          <button className="btn-text" onClick={onOpenSettings}>
            配置 Calibre / 文件夹书库
          </button>
        </div>
        {uploadMsg && <p className="muted small">{uploadMsg}</p>}
      </div>
    );
  }

  const title = shelfTitle(prefs.shelf, libs);

  return (
    <div
      className={drawer ? "library-shell drawer-open" : "library-shell"}
      onDragOver={(e) => {
        if (!caps.desktop) return;
        e.preventDefault();
        setDragOver(true);
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDragOver(false);
      }}
      onDrop={(e) => {
        if (!caps.desktop) return;
        e.preventDefault();
        setDragOver(false);
        if (e.dataTransfer.files.length) void handleUploadFiles(e.dataTransfer.files);
      }}
    >
      <input
        ref={fileInputRef}
        type="file"
        accept=".epub"
        multiple
        hidden
        onChange={(e) => {
          if (e.target.files?.length) void handleUploadFiles(e.target.files);
          e.target.value = "";
        }}
      />
      {dragOver && <div className="drop-overlay">松开鼠标，立即导入 EPUB 到书架</div>}
      <Sidebar
        books={pool}
        libs={libs}
        shelf={prefs.shelf}
        onSelect={(shelf) => {
          update({ shelf });
          setDrawer(false);
        }}
        onSettings={onOpenSettings}
        onPapers={onOpenPapers}
        onQueue={onOpenQueue}
        onVocab={onOpenVocab}
      />
      {drawer && <div className="scrim" onClick={() => setDrawer(false)} />}

      <div className="library">
        <header className="lib-header">
          <button className="icon-btn menu-btn" onClick={() => setDrawer(true)} aria-label="打开侧边栏">
            <Icon name="list" />
          </button>
          <h1 className="lib-title">{title}</h1>
          <input
            className="search"
            type="search"
            placeholder="搜索书名、作者、标签"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          {caps.desktop && (
            <button className="btn upload-btn" disabled={uploading} onClick={() => fileInputRef.current?.click()} title="无需 Calibre，直接导入 .epub 电子书">
              {uploading ? "导入中…" : "+ 导入 EPUB"}
            </button>
          )}
        </header>
        {uploadMsg && <div className="toast">{uploadMsg}</div>}

        {caps.desktop && !query && prefs.shelf === "shelf:all" && <ListeningCard />}

        {recent.length > 0 && !query && prefs.shelf === "shelf:all" && (
          <section>
            <h2 className="section-title">继续收听</h2>
            <div className="recent-row">
              {recent.map((b) => (
                <button key={b.key} className="recent-card" onClick={() => onOpen(b.key)}>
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
            <span className="muted small">{shown.length} 本</span>
            <label className="check">
              <input
                type="checkbox"
                checked={prefs.listenableOnly}
                onChange={(e) => update({ listenableOnly: e.target.checked })}
              />
              只看可听的
            </label>
            <label className="sort">
              排序
              <select value={prefs.sort} onChange={(e) => update({ sort: e.target.value as Sort })}>
                {SORTS.map((s) => (
                  <option key={s.key} value={s.key}>
                    {s.label}
                  </option>
                ))}
              </select>
            </label>
          </div>
          {shown.length === 0 ? (
            <div className="center-note">这里还没有书</div>
          ) : (
            <div className="grid">
              {shown.map((b) => (
                <button
                  key={b.key}
                  className={b.importable ? "book" : "book disabled"}
                  onClick={() => b.importable && onOpen(b.key)}
                  title={b.importable ? b.title : `没有 EPUB，请先在 Calibre 里转换（现有：${b.formats.join(", ")}）`}
                >
                  <div className="cover-wrap">
                    <Cover book={b} />
                    {b.progress && (
                      <div className="bar overlay">
                        <div style={{ width: `${percent(b)}%` }} />
                      </div>
                    )}
                    {status(b) === "finished" && <span className="badge">听完</span>}
                  </div>
                  <div className="book-title">{b.title}</div>
                  <div className="book-author">{b.authors.join("、")}</div>
                </button>
              ))}
            </div>
          )}
        </section>
      </div>

    </div>
  );
}

function shelfTitle(shelf: Shelf, libs: LibraryInfo[]): string {
  const [group, ...rest] = shelf.split(":");
  const key = rest.join(":");
  if (group === "shelf") return SHELVES.find((s) => s.key === key)?.label ?? "全部书籍";
  if (group === "lib") return libs.find((l) => l.id === key)?.name ?? "书库";
  if (group === "lang") return LANG_LABEL[key as Lang] ?? key;
  if (group === "format") return FORMATS.find((f) => f.key === key)?.label ?? key;
  return key;
}

const SHELVES = [
  { key: "all", label: "全部书籍" },
  { key: "listening", label: "在听" },
  { key: "finished", label: "听完" },
  { key: "recent", label: `最近添加` },
];

const FORMATS = [
  { key: "epub", label: "EPUB" },
  { key: "none", label: "没有 EPUB" },
];

function Sidebar({
  books,
  libs,
  shelf,
  onSelect,
  onSettings,
  onPapers,
  onQueue,
  onVocab,
}: {
  books: Book[];
  libs: LibraryInfo[];
  shelf: Shelf;
  onSelect: (s: Shelf) => void;
  onSettings: () => void;
  onPapers: () => void;
  onQueue: () => void;
  onVocab: () => void;
}) {
  const counts = useMemo(() => {
    const c = (pred: (b: Book) => boolean) => books.filter(pred).length;
    return {
      shelf: Object.fromEntries(SHELVES.map((s) => [s.key, c((b) => matches(b, `shelf:${s.key}`))])),
      lib: Object.fromEntries(libs.map((l) => [l.id, c((b) => b.lib === l.id)])),
      lang: Object.fromEntries((["zh", "en", "ja"] as Lang[]).map((l) => [l, c((b) => bookLang(b) === l)])),
      format: Object.fromEntries(FORMATS.map((f) => [f.key, c((b) => formatGroup(b) === f.key)])),
      series: countBy(books, (b) => (b.series ? [b.series] : [])),
      authors: countBy(books, (b) => b.authors),
      tags: countBy(books, (b) => b.tags),
    };
  }, [books, libs]);

  const item = (key: Shelf, label: string, count: number) => (
    <button key={key} className={shelf === key ? "side-item on" : "side-item"} onClick={() => onSelect(key)}>
      <span className="side-label">{label}</span>
      <span className="side-count">{count}</span>
    </button>
  );

  return (
    <nav className="sidebar" aria-label="书库导航">
      <div className="brand">
        <img src={asset("favicon.svg")} alt="" width={26} height={26} />
        Auris
      </div>
      <div className="side-scroll">
        <div className="side-group">
          {SHELVES.map((s) => item(`shelf:${s.key}`, s.label, counts.shelf[s.key]))}
        </div>
        {caps.desktop && (
          <div className="side-group">
            <div className="side-head">阅读与学习</div>
            <button className="side-item" onClick={onVocab}>
              <span className="side-label">生词本</span>
              <Icon name="chevron" />
            </button>
            <button className="side-item" onClick={onPapers}>
              <span className="side-label">论文（Zotero）</span>
              <Icon name="chevron" />
            </button>
            <button className="side-item" onClick={onQueue}>
              <span className="side-label">语音生成队列</span>
              <Icon name="chevron" />
            </button>
          </div>
        )}
        {libs.length > 1 && (
          <div className="side-group">
            <div className="side-head">书库</div>
            {libs.map((l) => item(`lib:${l.id}`, l.name, counts.lib[l.id] ?? 0))}
          </div>
        )}
        <div className="side-group">
          <div className="side-head">语言</div>
          {(["zh", "en", "ja"] as Lang[]).map((l) => counts.lang[l] > 0 && item(`lang:${l}`, LANG_LABEL[l], counts.lang[l]))}
        </div>
        {counts.series.length > 0 && (
          <CollapsibleGroup title="系列" entries={counts.series} render={([k, n]) => item(`series:${k}`, k, n)} />
        )}
        {counts.tags.length > 0 && (
          <CollapsibleGroup title="标签" entries={counts.tags} render={([k, n]) => item(`tag:${k}`, k, n)} />
        )}
        {counts.authors.length > 0 && (
          <CollapsibleGroup title="作者" entries={counts.authors} render={([k, n]) => item(`author:${k}`, k, n)} />
        )}
        <div className="side-group">
          <div className="side-head">格式</div>
          {FORMATS.map((f) => counts.format[f.key] > 0 && item(`format:${f.key}`, f.label, counts.format[f.key]))}
        </div>
      </div>
      <button className="side-item side-footer" onClick={onSettings}>
        <Icon name="gear" />
        <span className="side-label">设置</span>
      </button>
    </nav>
  );
}

const COLLAPSED = 6;

function CollapsibleGroup({
  title,
  entries,
  render,
}: {
  title: string;
  entries: [string, number][];
  render: (e: [string, number]) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const visible = open ? entries : entries.slice(0, COLLAPSED);
  return (
    <div className="side-group">
      <div className="side-head">{title}</div>
      {visible.map(render)}
      {entries.length > COLLAPSED && (
        <button className="side-more" onClick={() => setOpen(!open)}>
          {open ? "收起" : `更多（${entries.length - COLLAPSED}）`}
        </button>
      )}
    </div>
  );
}

export function Cover({ book, size }: { book: Pick<Book, "key" | "title" | "has_cover">; size?: "small" }) {
  const cls = size === "small" ? "cover small" : "cover";
  if (!book.has_cover) {
    return (
      <div className={`${cls} placeholder`}>
        <span>{book.title.slice(0, 12)}</span>
      </div>
    );
  }
  return <img className={cls} src={api.coverUrl(book.key)} alt="" loading="lazy" />;
}
