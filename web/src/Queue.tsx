import { useCallback, useEffect, useState } from "react";
import { api, serverDown, type PregenQueue, type QueuedBook } from "./api";
import { Icon } from "./icons";
import { Cover } from "./Library";
import { duration } from "./Settings";

const POLL_MS = 5000;

function bookStatus(b: QueuedBook, q: PregenQueue): string {
  if (b.done_at) return b.done >= b.total ? "已完成" : `已完成，${b.total - b.done} 句未能生成（用快速语音）`;
  if (q.online === false) return "等待 Lark 语音服务";
  if (b.active) return "生成中";
  return "排队中";
}

/** Every book queued for the narrator and how far each one is. */
export function Queue({ onOpen, onBack }: { onOpen: (key: string) => void; onBack: () => void }) {
  const [queue, setQueue] = useState<PregenQueue | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(
    () =>
      api.pregenQueue().then(
        (q) => {
          setQueue(q);
          setError(null);
        },
        (e: Error) => setError(serverDown(e) ? `${e.message}（正在重试…）` : e.message),
      ),
    [],
  );

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), POLL_MS);
    return () => window.clearInterval(timer);
  }, [load]);

  const remove = async (key: string) => {
    setBusy(key);
    try {
      await api.stopPregen(key);
      await load();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  const books = queue?.books ?? [];
  const finished = books.filter((b) => b.done_at).length;
  const done = books.reduce((n, b) => n + b.done, 0);
  const total = books.reduce((n, b) => n + b.total, 0);

  return (
    <div className="library queue-page">
      <header className="lib-header">
        <button className="icon-btn" onClick={onBack} aria-label="返回书库">
          <Icon name="back" />
        </button>
        <h1 className="lib-title">语音生成队列</h1>
      </header>
      {error && <p className="err small">{error}</p>}
      {queue && books.length === 0 && (
        <p className="muted small">队列是空的。打开一本书，在声音面板里选「整本预生成」，它就会排到这里。</p>
      )}
      {queue && books.length > 0 && (
        <>
          <div className="queue-summary small">
            <span>
              {finished} / {books.length} 本已完成 · {done} / {total} 句
              {queue.eta_secs != null && finished < books.length && ` · 全部完成还要${duration(queue.eta_secs)}`}
            </span>
            <span className="muted">
              {queue.voice.replace(/^cosy:/, "")}
              {queue.engine && ` · ${queue.engine}`}
            </span>
          </div>
          {queue.online === false && (
            <p className="err small">Lark 语音服务未运行，启动后自动继续{queue.error ? `：${queue.error}` : ""}</p>
          )}
          <ul className="queue-list">
            {books.map((b) => (
              <li className="queue-item" key={b.key}>
                <button className="queue-main" onClick={() => onOpen(b.key)} title="打开这本书">
                  <Cover book={b} size="small" />
                  <div className="queue-text">
                    <strong className="small queue-title">{b.title}</strong>
                    <div className="bar" title={`${b.done} / ${b.total} 句`}>
                      <div style={{ width: `${b.total > 0 ? (b.done / b.total) * 100 : 0}%` }} />
                    </div>
                    <span className="muted small">
                      {b.done} / {b.total} 句 · {bookStatus(b, queue)}
                    </span>
                  </div>
                </button>
                {!b.done_at && (
                  <button className="btn-text" disabled={busy === b.key} onClick={() => void remove(b.key)} title="已生成的音频会保留">
                    移出队列
                  </button>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}
