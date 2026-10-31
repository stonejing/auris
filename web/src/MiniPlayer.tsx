import { useEffect, useState, useSyncExternalStore } from "react";
import { Cover } from "./Library";
import { Icon } from "./icons";
import type { Session } from "./main";

/** Bottom bar shown outside the player while a book is loaded. */
export function MiniPlayer({ session, onOpen, onClose }: { session: Session; onOpen: () => void; onClose: () => void }) {
  const { engine, book } = session;
  const state = useSyncExternalStore(engine.subscribe, engine.getState);
  const chIdx = engine.chapterIndexOf(state.seq);
  const [sentence, setSentence] = useState("");

  useEffect(() => {
    let live = true;
    engine.loadChapter(chIdx).then((ch) => {
      const s = ch.paras.flatMap((p) => p.sentences).find((x) => x.seq === state.seq);
      if (live) setSentence(s?.text ?? "");
    });
    return () => {
      live = false;
    };
  }, [engine, chIdx, state.seq]);

  const total = engine.outline.total;
  const pct = total > 0 ? ((state.seq + 1) / total) * 100 : 0;

  return (
    <div className="mini" role="region" aria-label="正在收听">
      <div className="progress">
        <div style={{ width: `${pct}%` }} />
      </div>
      <div className="mini-row">
        <button className="mini-main" onClick={onOpen} title="打开播放页">
          <Cover book={book} size="small" />
          <div className="mini-text">
            <div className="small">
              <strong>{book.title}</strong>
              <span className="muted"> · {engine.chapterInfo(chIdx)?.title}</span>
            </div>
            <div className="muted small">{state.error ? <span className="err">{state.error}</span> : sentence}</div>
          </div>
        </button>
        <div className="transport">
          <button className="icon-btn" onClick={() => void engine.advance(-1)} aria-label="上一句">
            <Icon name="prev" />
          </button>
          <button className="play-btn small" onClick={() => engine.toggle()} aria-label="播放/暂停">
            {state.loading ? <span className="spinner" /> : <Icon name={state.playing ? "pause" : "play"} />}
          </button>
          <button className="icon-btn" onClick={() => void engine.advance(1)} aria-label="下一句">
            <Icon name="next" />
          </button>
          <button className="icon-btn" onClick={onClose} title="停止并关闭" aria-label="停止并关闭">
            <Icon name="close" />
          </button>
        </div>
      </div>
    </div>
  );
}
