import { useEffect, useMemo, useState } from "react";
import { api, type VocabEntry } from "./api";
import { Icon } from "./icons";

export function Vocab({
  onBack,
  onOpenBook,
  onOpenSettings,
}: {
  onBack: () => void;
  onOpenBook: (key: string) => void;
  onOpenSettings: () => void;
}) {
  const [entries, setEntries] = useState<VocabEntry[] | null>(null);
  const [hpConnected, setHpConnected] = useState(false);
  const [query, setQuery] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api.vocab().then(setEntries, (e: Error) => setError(e.message));
    api.hpStatus().then((s) => setHpConnected(s.configured), () => undefined);
  }, []);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (entries ?? []).filter((e) => {
      if (!q) return true;
      return [e.term, e.lemma, e.meaning, e.context, e.book_title].some((s) => s.toLowerCase().includes(q));
    });
  }, [entries, query]);

  const remove = async (id: number) => {
    try {
      await api.deleteVocab(id);
      setEntries((cur) => cur?.filter((x) => x.id !== id) ?? null);
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <div className="vocab-page">
      <header className="settings-top">
        <button className="icon-btn" onClick={onBack} aria-label="返回书库" title="返回书库">
          <Icon name="back" />
        </button>
        <h1>生词本</h1>
        <span className="muted small grow">{entries ? `${entries.length} 个词` : ""}</span>
        <div className="inline">
          <a className="btn-text" href={api.exportVocabUrl("anki")} download="auris-vocab-anki.tsv">
            导出 Anki
          </a>
          <a className="btn-text" href={api.exportVocabUrl("md")} download="auris-vocab.md">
            导出 Markdown
          </a>
        </div>
      </header>

      <div className="vocab-body">
        <div className="banner vocab-banner">
          <Icon name="info" />
          <span>
            {hpConnected
              ? "已连接 Happy Path：阅读英文/日文书时查过的词会自动进入 Happy Path 间隔重复复习队列；这里保存你在本地手动收藏或导出的生词。"
              : "生词本支持一键导出 Anki 卡片和 Markdown。连接 Happy Path 后，还可解锁整章生词自动下划线与间隔重复复习闭环。"}
          </span>
          {!hpConnected && (
            <button className="btn-text" onClick={onOpenSettings}>
              去配置
            </button>
          )}
        </div>

        <div className="vocab-search-row">
          <input
            className="search"
            type="search"
            placeholder="搜索单词、释义、原句或书名"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>

        {error && <p className="err small">{error}</p>}
        {!entries ? (
          <div className="center-note">正在读取生词本…</div>
        ) : filtered.length === 0 ? (
          <div className="center-note">
            <p>{entries.length === 0 ? "生词本还是空的" : "没有匹配的词条"}</p>
            <p className="muted small">在阅读界面点击英文或日文单词，或划词翻译后点击「加入生词本」，即可附带原句收藏到这里。</p>
          </div>
        ) : (
          <ul className="vocab-list">
            {filtered.map((e) => (
              <li key={e.id} className="vocab-card">
                <div className="vocab-head">
                  <strong className="vocab-term">{e.term}</strong>
                  {e.reading && <span className="muted small">{e.reading}</span>}
                  <span className="hp-chip hp-new">{e.language.toUpperCase()}</span>
                  <span className="grow" />
                  <button className="btn-text danger small" onClick={() => void remove(e.id)}>
                    删除
                  </button>
                </div>
                {e.meaning && <div className="vocab-meaning">{e.meaning}</div>}
                {e.context && <blockquote className="vocab-context">{e.context}</blockquote>}
                <div className="vocab-meta muted small">
                  {e.book && e.book_title ? (
                    <button className="btn-text small" onClick={() => onOpenBook(e.book!)}>
                      《{e.book_title}》
                    </button>
                  ) : e.book_title ? (
                    <span>《{e.book_title}》</span>
                  ) : null}
                  <span>{e.created_at.slice(0, 10)}</span>
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
