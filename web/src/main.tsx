import { StrictMode, Suspense, lazy, useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { createRoot } from "react-dom/client";
import { api, apiFetch, caps, loadCaps, serverDown, type BookDetail, type SettingsView } from "./api";
import { Engine } from "./engine";
import { Library } from "./Library";
import { Login } from "./Login";
import { MiniPlayer } from "./MiniPlayer";
import { Papers } from "./Papers";
import { Player } from "./Player";
import { SettingsPage } from "./SettingsPage";
import "./styles.css";

/** The PDF reader brings pdf.js along; loaded only when a paper is opened. */
const PaperReader = lazy(() => import("./PaperReader").then((m) => ({ default: m.PaperReader })));

/**
 * `#/` is the library, `#/book/<library>/<id>` the player, `#/settings` the
 * settings page. `#/book/<id>`, from before there were several libraries, is a
 * book in the main library.
 */
function parseRoute(): string | null {
  const m = /^#\/book\/(?:([a-z0-9-]+)\/)?(\d+)/.exec(window.location.hash);
  return m ? `${m[1] ?? "main"}/${m[2]}` : null;
}

function isSettingsRoute(): boolean {
  return window.location.hash.startsWith("#/settings");
}

/** `#/papers` is the list of papers (`""`), `#/paper/<key>` one paper; null elsewhere. */
function parsePaperRoute(): string | null {
  if (window.location.hash.startsWith("#/papers")) return "";
  const m = /^#\/paper\/([A-Za-z0-9]+)/.exec(window.location.hash);
  return m ? m[1] : null;
}

/** The book being listened to. It outlives the player page, so audio keeps going anywhere in the app. */
export interface Session {
  book: BookDetail;
  engine: Engine;
}

const OPEN_RETRY_MS = 2000;

function App() {
  const [bookKey, setBookKey] = useState(parseRoute);
  const [onSettings, setOnSettings] = useState(isSettingsRoute);
  const [paperRoute, setPaperRoute] = useState(parsePaperRoute);
  const [settings, setSettings] = useState<SettingsView | null>(null);
  const [session, setSession] = useState<Session | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);
  const sessionRef = useRef<Session | null>(null);
  const loading = useRef<string | null>(null);

  useEffect(() => {
    const onHash = () => {
      setBookKey(parseRoute());
      setOnSettings(isSettingsRoute());
      setPaperRoute(parsePaperRoute());
    };
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  // Also on opening the settings page or the voice panel: voices come and go
  // with Lark (started later, a voice or model added) while the page stays open.
  const refreshSettings = useCallback(() => {
    api.settings().then(setSettings, () => undefined);
  }, []);
  useEffect(refreshSettings, [refreshSettings, onSettings]);

  // Opening a different book replaces the session (and stops the old book).
  useEffect(() => {
    if (bookKey === null || sessionRef.current?.book.key === bookKey || loading.current === bookKey) return;
    loading.current = bookKey;
    setOpenError(null);
    let timer = 0;
    const open = () =>
      Promise.all([api.book(bookKey), api.outline(bookKey), api.settings()]).then(
        ([book, outline, s]) => {
          if (loading.current !== bookKey) return;
          loading.current = null;
          sessionRef.current?.engine.destroy();
          const next = { book, engine: new Engine(bookKey, outline, book.progress?.seq ?? 0, book.rate ?? s.settings.rate) };
          sessionRef.current = next;
          setSession(next);
          setSettings(s);
        },
        (e: Error) => {
          if (loading.current !== bookKey) return;
          if (serverDown(e)) {
            // The server is restarting: try again rather than give up on the book.
            setOpenError(`${e.message}（正在重试…）`);
            timer = window.setTimeout(open, OPEN_RETRY_MS);
            return;
          }
          loading.current = null;
          setOpenError(e.message);
        },
      );
    open();
    return () => {
      if (!timer) return;
      // Left while waiting to retry: coming back must start over.
      window.clearTimeout(timer);
      if (loading.current === bookKey) loading.current = null;
    };
  }, [bookKey]);

  const goLibrary = useCallback(() => {
    window.location.hash = "#/";
  }, []);
  const goBook = useCallback((key: string) => {
    window.location.hash = `#/book/${key}`;
  }, []);

  const changeSettings = useCallback((patch: Partial<SettingsView["settings"]>) => {
    setSettings((cur) => {
      if (!cur) return cur;
      const next = { ...cur, settings: { ...cur.settings, ...patch } };
      api.saveSettings(next.settings).catch(() => undefined);
      return next;
    });
    const cur = sessionRef.current;
    if (!cur) return;
    // A book with its own rate keeps it when the default changes.
    if (patch.rate !== undefined) {
      if (cur.book.rate === null) cur.engine.setRate(patch.rate);
    } else cur.engine.resetVoices();
  }, []);

  /** The open book's own rate; null goes back to the default in the settings. */
  const changeBookRate = useCallback(
    (rate: number | null) => {
      const cur = sessionRef.current;
      if (!cur) return;
      const next = { ...cur, book: { ...cur.book, rate } };
      sessionRef.current = next;
      setSession(next);
      cur.engine.setRate(rate ?? settings?.settings.rate ?? 1);
      api.saveBookRate(cur.book.key, rate).catch(() => undefined);
    },
    [settings],
  );

  const closeSession = useCallback(() => {
    sessionRef.current?.engine.destroy();
    sessionRef.current = null;
    setSession(null);
  }, []);

  let view;
  if (onSettings) {
    view = (
      <SettingsPage
        settings={settings}
        onSettingsChange={changeSettings}
        onBack={goLibrary}
        onBeforePreview={() => sessionRef.current?.engine.pause()}
      />
    );
  } else if (paperRoute !== null && !caps.desktop) {
    // Papers live in Zotero on the desktop.
    view = <Library onOpen={goBook} onOpenSettings={() => (window.location.hash = "#/settings")} onOpenPapers={goLibrary} />;
  } else if (paperRoute === "") {
    view = <Papers onOpen={(key) => (window.location.hash = `#/paper/${key}`)} onBack={goLibrary} />;
  } else if (paperRoute !== null) {
    view = (
      <Suspense fallback={<div className="center-note">正在打开 PDF…</div>}>
        <PaperReader key={paperRoute} paperKey={paperRoute} settings={settings} onBack={() => (window.location.hash = "#/papers")} />
      </Suspense>
    );
  } else if (bookKey === null) {
    view = (
      <Library
        onOpen={goBook}
        onOpenSettings={() => (window.location.hash = "#/settings")}
        onOpenPapers={() => (window.location.hash = "#/papers")}
      />
    );
  } else if (session?.book.key === bookKey && settings) {
    view = (
      <Player
        engine={session.engine}
        book={session.book}
        settings={settings}
        onSettingsChange={changeSettings}
        onSettingsOpen={refreshSettings}
        onBookRateChange={changeBookRate}
        onBack={goLibrary}
      />
    );
  } else if (openError) {
    view = (
      <div className="center-note">
        <p>无法打开：{openError}</p>
        <button className="btn" onClick={goLibrary}>
          返回书库
        </button>
      </div>
    );
  } else {
    view = <div className="center-note">正在解析这本书…（首次打开需要几秒）</div>;
  }

  const showMini = session !== null && session.book.key !== bookKey;
  return (
    <div className="app">
      <div className="view">{view}</div>
      {showMini && <MiniPlayer session={session} onOpen={() => goBook(session.book.key)} onClose={closeSession} />}
      {session && <MediaControls session={session} />}
    </div>
  );
}

/** Media keys, the OS "now playing" card and keyboard shortcuts, wherever you are in the app. */
function MediaControls({ session }: { session: Session }) {
  const { engine, book } = session;
  const state = useSyncExternalStore(engine.subscribe, engine.getState);
  const chapterTitle = engine.chapterInfo(engine.chapterIndexOf(state.seq))?.title;

  useEffect(() => {
    if (!("mediaSession" in navigator)) return;
    navigator.mediaSession.metadata = new MediaMetadata({
      title: chapterTitle ?? book.title,
      artist: book.authors.join("、"),
      album: book.title,
      artwork: book.has_cover ? [{ src: api.coverUrl(book.key), type: "image/jpeg" }] : [],
    });
  }, [book, chapterTitle]);

  useEffect(() => {
    if ("mediaSession" in navigator) navigator.mediaSession.playbackState = state.playing ? "playing" : "paused";
  }, [state.playing]);

  useEffect(() => {
    if (!("mediaSession" in navigator)) return;
    const ms = navigator.mediaSession;
    ms.setActionHandler("play", () => void engine.play());
    ms.setActionHandler("pause", () => engine.pause());
    ms.setActionHandler("nexttrack", () => void engine.advance(1));
    ms.setActionHandler("previoustrack", () => void engine.advance(-1));
    return () => {
      for (const a of ["play", "pause", "nexttrack", "previoustrack"] as const) ms.setActionHandler(a, null);
    };
  }, [engine]);

  // Space play/pause, ←/→ sentence, PageUp/PageDown chapter — except while typing.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target;
      if (t instanceof HTMLInputElement || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement) return;
      if (e.code === "Space") {
        e.preventDefault();
        // Held down, the key repeats: one press is one toggle.
        if (!e.repeat) engine.toggle();
      } else if (e.key === "ArrowRight") void engine.advance(1);
      else if (e.key === "ArrowLeft") void engine.advance(-1);
      else if (e.key === "PageDown") engine.jumpChapter(1);
      else if (e.key === "PageUp") engine.jumpChapter(-1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [engine]);

  return null;
}

/** The cloud wants a login first; the desktop app never does. */
function Root({ loggedIn }: { loggedIn: boolean }) {
  const [ok, setOk] = useState(loggedIn);
  useEffect(() => {
    const out = () => setOk(false);
    window.addEventListener("auris-logged-out", out);
    return () => window.removeEventListener("auris-logged-out", out);
  }, []);
  return ok ? <App /> : <Login />;
}

void loadCaps().then(async (c) => {
  // Any request that needs a device tells whether this browser is logged in.
  const loggedIn = !c.login || (await apiFetch("/api/auth/devices").then((r) => r.ok, () => false));
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <Root loggedIn={loggedIn} />
    </StrictMode>,
  );
});
