export type Lang = "zh" | "en" | "ja";

export interface Progress {
  /** The book's key, `<library>/<id>`. */
  book: string;
  seq: number;
  chapter: number;
  total: number;
  updated_at: string;
}

export interface Book {
  /** `<library>/<id>`: Calibre ids repeat across libraries, keys do not. */
  key: string;
  lib: string;
  id: number;
  title: string;
  authors: string[];
  languages: string[];
  formats: string[];
  tags: string[];
  series: string | null;
  series_index: number | null;
  has_cover: boolean;
  added: string;
  importable: boolean;
  progress: Progress | null;
}

export interface BookDetail extends Book {
  description: string[];
  /** The book's own speaking rate; null follows the settings. */
  rate: number | null;
  /** Desktop, while logged in to the cloud: put on the cloud shelf by hand. Absent otherwise. */
  cloud_wanted?: boolean;
}

export interface ChapterInfo {
  idx: number;
  title: string;
  first_seq: number;
  count: number;
  /** Depth in the table of contents: 0 top level, 1 a chapter inside a part, … */
  level: number;
  /** Characters the narrator speaks in it (the desktop app; absent on the cloud). */
  chars?: number;
}

/** Seconds listened on one calendar day (`YYYY-MM-DD`). */
export interface ListenDay {
  day: string;
  seconds: number;
}

export interface Listening {
  days: ListenDay[];
  goal_minutes: number;
  /** Books listened to the end. */
  finished: number;
}

export interface Outline {
  chapters: ChapterInfo[];
  total: number;
}

export interface Sentence {
  seq: number;
  text: string;
  speak: boolean;
  lang: Lang;
  br: boolean;
  /** Japanese text in parts, with kana readings over kanji. */
  ruby?: RubyPart[];
  /** Japanese words that can be looked up, by UTF-16 offsets into `text`. */
  words?: JaWord[];
}

export interface JaWord {
  from: number;
  to: number;
  /** The dictionary form, which is what gets looked up. */
  lemma: string;
}

/** A piece of a sentence; the texts of all parts, hidden ones included, make up the sentence. */
export interface RubyPart {
  text: string;
  rt?: string;
  /** The book's own bracketed reading, shown instead as `rt` over the kanji before it. */
  hidden?: boolean;
}

export interface Para {
  /** An image's one sentence holds its path inside the book (see `imageUrl`). */
  kind: "heading" | "para" | "image";
  sentences: Sentence[];
}

export interface ChapterView {
  idx: number;
  paras: Para[];
}

/** A spoken word: `[startMs, endMs, from, to]`, with `from..to` an index range in the sentence text. */
export type WordSpan = [number, number, number, number];

export interface Clip {
  seq: number;
  url: string;
  voice: string;
  /** The narrator's pre-generated audio rather than the fast voice. */
  narrated: boolean;
  /** When each word is spoken; empty when the voice does not say (the player estimates). */
  words: WordSpan[];
}

/** Whole-book narration by one of the local Lark speech service's engines. */
export interface Pregen {
  queued: boolean;
  done_at: string | null;
  done: number;
  total: number;
  /** This book is being narrated right now. */
  active: boolean;
  /** null until the service was first checked. */
  online: boolean | null;
  error: string | null;
  eta_secs: number | null;
  voice: string;
  /** The Lark engine; empty for Lark's default. */
  engine: string;
  style: string;
}

/** A book in the narrator's queue. */
export interface QueuedBook {
  key: string;
  title: string;
  authors: string[];
  has_cover: boolean;
  done: number;
  total: number;
  done_at: string | null;
  active: boolean;
}

/** The narrator's whole queue, in the order it takes the books, finished ones last. */
export interface PregenQueue {
  books: QueuedBook[];
  online: boolean | null;
  error: string | null;
  eta_secs: number | null;
  voice: string;
  engine: string;
}

/** One of the engines Lark can narrate with. */
export interface LarkEngine {
  id: string;
  /** The model, e.g. Fun-CosyVoice3-0.5B. */
  label: string;
  loaded: boolean;
  /** The one Lark gives apps that name none. */
  default: boolean;
}

export interface Note {
  id: number;
  book: string;
  seq: number;
  quote: string;
  note: string;
  created_at: string;
}

export interface Voice {
  id: string;
  lang: Lang;
  name: string;
}

export interface Settings {
  voice_zh: string | null;
  voice_en: string | null;
  voice_ja: string | null;
  rate: number;
  /** Play the narrator's pre-generated audio where there is some. */
  narrated: boolean;
}

export interface SettingsView {
  settings: Settings;
  voices: Voice[];
  defaults: Record<Lang, string>;
  /** A translation engine is configured. */
  translate: boolean;
}

export interface TranslationWord {
  term: string;
  reading: string;
  meaning: string;
}

export interface Translation {
  translation: string;
  notes: string;
  words: TranslationWord[];
  source: Lang;
  target: Lang;
  cached: boolean;
}

export type HpStatus = "unseen" | "new" | "learning" | "known" | "unlisted";

/** Happy Path's answer to a lookup; `pending` means it was queued locally to resend. */
export interface HpLookup {
  term: string;
  language: string;
  found: boolean;
  status: HpStatus;
  queued: boolean;
  reading?: string;
  meaning?: string;
  example?: { sentence: string; translation?: string };
  /** The dictionary form, when the term as written is an inflection (ran → run). */
  lemma?: string;
  pending?: boolean;
}

/** Happy Path's answer to marking a word known (or taking it back). */
export interface HpKnown {
  term: string;
  /** The dictionary form that was marked. */
  lemma: string;
  status: HpStatus;
  previousStatus: HpStatus;
}

export interface HpWord {
  term: string;
  sentence: string;
  sourceRef: string;
  status: HpStatus;
  lookedUpAt: string;
  meaning?: string;
}

/** A PDF in Zotero. */
export interface Paper {
  /** The Zotero attachment key. */
  key: string;
  item_key: string | null;
  title: string;
  authors: string[];
  year: string | null;
  venue: string | null;
  collections: string[];
  added: string;
  /** The page last read (1-based). */
  page: number | null;
  read_at: string | null;
}

export interface PaperDetail extends Paper {
  /** The Markdown file its notes go to in Obsidian; null when no folder is set. */
  obsidian_file: string | null;
}

export interface PaperNote {
  id: number;
  paper: string;
  page: number;
  quote: string;
  note: string;
  created_at: string;
}

export interface PaperWord {
  term: string;
  page: number;
  sentence: string;
  meaning: string;
  created_at: string;
}

export interface Secret {
  configured: boolean;
  /** The key's last characters, e.g. "…KaUw". */
  hint: string | null;
}

export interface DirStats {
  files: number;
  bytes: number;
}

/** A Calibre library or plain EPUB folder as Auris uses it. */
export interface LibraryInfo {
  id: string;
  name: string;
  path: string;
  kind?: "calibre" | "folder";
  ok: boolean;
  books: number;
  importable: number;
}

export interface VocabEntry {
  id: number;
  term: string;
  lemma: string;
  language: string;
  reading: string;
  meaning: string;
  context: string;
  book: string | null;
  book_title: string;
  seq: number;
  created_at: string;
}

export interface PronunciationOverride {
  id: number;
  pattern: string;
  replacement: string;
  created_at: string;
}

export interface LibrariesView {
  libraries: LibraryInfo[];
  /** `AURIS_LIBRARY` is set, so edits are saved but not used. */
  overridden: boolean;
}

/** `config.json` as saved, plus what the settings page shows about it. */
export interface ConfigView {
  libraries: LibraryInfo[];
  gemini: Secret;
  gemini_model: string;
  openai_translate_url: string;
  openai_translate_key: Secret;
  openai_translate_model: string;
  translate_provider: "gemini" | "openai";
  tts_api_url: string;
  tts_api_key: Secret;
  tts_api_model: string;
  tts_api_voices: string;
  tts_api_instructions: string;
  lark_url: string;
  narrator_voice: string;
  /** The Lark engine for narration; empty for Lark's default. */
  narrator_engine: string;
  narrator_style: string;
  happypath: Secret;
  happypath_url: string;
  happypath_pending: number;
  /** Zotero's data directory; empty when none was found. */
  zotero_dir: string;
  zotero_ok: boolean;
  /** The Obsidian folder paper notes go to; empty when not set. */
  obsidian_dir: string;
  lan: boolean;
  port: number;
  lan_urls: string[];
  config_path: string;
  data_dir: string;
  cache_dir: string;
  audio: DirStats;
  translations: number;
  restart_needed: boolean;
  version: string;
}

/** Fields to change; a key of `""` removes that service. */
export interface ConfigPatch {
  gemini_key?: string;
  gemini_model?: string;
  openai_translate_url?: string;
  openai_translate_key?: string;
  openai_translate_model?: string;
  translate_provider?: "gemini" | "openai";
  tts_api_url?: string;
  tts_api_key?: string;
  tts_api_model?: string;
  tts_api_voices?: string;
  tts_api_instructions?: string;
  lark_url?: string;
  narrator_voice?: string;
  narrator_engine?: string;
  narrator_style?: string;
  happypath_key?: string;
  happypath_url?: string;
  /** `""` goes back to the folder Zotero itself uses. */
  zotero_dir?: string;
  /** `""` stops writing paper notes to Obsidian. */
  obsidian_dir?: string;
  lan?: boolean;
  port?: number;
}

export interface TestResult {
  ok: boolean;
  message: string;
}

export interface Cleared {
  files: number;
  bytes: number;
  kept: number;
}

/** What the server this page came from can do: the desktop app, or Auris Cloud. */
export interface Capabilities {
  kind: "desktop" | "cloud";
  /** Calibre libraries, papers, Happy Path, Lark and the narrator. */
  desktop: boolean;
  /** Requests need this browser to be logged in. */
  login: boolean;
}

/**
 * Where the API is. Empty for the desktop app, which serves this page itself;
 * the cloud build (`npm run build:cloud`) is served from Cloudflare Pages and
 * talks to Auris Cloud on its own domain, sending the login cookie along.
 */
const API_BASE = (import.meta.env.VITE_API_BASE ?? "").replace(/\/$/, "");

/** Set once at startup (see main.tsx), before anything renders. */
export let caps: Capabilities = API_BASE
  ? { kind: "cloud", desktop: false, login: true }
  : { kind: "desktop", desktop: true, login: false };
const CREDENTIALS: RequestCredentials = API_BASE ? "include" : "same-origin";

/** An address the API gives (`/api/…`), as this page has to ask for it. */
export function apiUrl(path: string): string {
  return path.startsWith("/api/") ? API_BASE + path : path;
}

/** `fetch` for the API's own addresses, with the login cookie. */
export function apiFetch(path: string, init?: RequestInit): Promise<Response> {
  return fetch(apiUrl(path), { credentials: CREDENTIALS, ...init });
}

/** Files of this page (the logo), wherever the build is served from. */
export const asset = (name: string) => `${import.meta.env.BASE_URL}${name}`;

export async function loadCaps(): Promise<Capabilities> {
  try {
    const res = await apiFetch("/api/capabilities");
    // An older desktop app has no such route: it is the desktop.
    if (res.ok) caps = (await res.json()) as Capabilities;
  } catch {
    // Server not up yet; the views retry on their own.
  }
  return caps;
}

/** The user this browser is logged in as, on the cloud. */
export interface Me {
  id: number;
  name: string;
  admin: boolean;
}

/** An account, as an admin sees it. */
export interface CloudUser {
  id: number;
  name: string;
  admin: boolean;
  created_at: string;
  books: number;
  devices: number;
}

/** The desktop app's link to Auris Cloud. */
export interface SyncStatus {
  /** The cloud's address while logged in, else null. */
  url: string | null;
  /** Who this desktop is logged in as. */
  user: string | null;
  /** Where the cloud is unless changed. */
  default_url: string;
  last_ok: string | null;
  error: string | null;
  books: number;
  pending: number;
  /** The narrator's audio on its way to the cloud. */
  clips: { on_cloud: number; waiting: number; error: string | null };
}

export interface CloudDevice {
  id: string;
  name: string;
  created_at: string;
  last_seen: string;
  /** The device asking. */
  this: boolean;
}

/**
 * The Auris server did not answer at all (restarting, or the dev proxy could
 * not reach it), as opposed to answering with an error. Worth retrying.
 */
export function serverDown(e: unknown): boolean {
  return e instanceof TypeError || (e instanceof Error && (e as Error & { down?: boolean }).down === true);
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await apiFetch(`/api${path}`, init);
  if (!res.ok) {
    let message = `${res.status} ${res.statusText}`;
    let explained = false;
    try {
      const body = (await res.json()) as { error?: string };
      if (body.error) {
        message = body.error;
        explained = true;
      }
    } catch {
      // Not JSON; keep the status line.
    }
    // Logged out on the cloud (from another device, say): back to the login page.
    if (res.status === 401 && caps.login) window.dispatchEvent(new Event("auris-logged-out"));
    // Our own errors always carry a message; a bare gateway error is the proxy.
    throw Object.assign(new Error(message), { down: !explained && res.status >= 502 && res.status <= 504 });
  }
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

function put(path: string, body: unknown): Promise<void> {
  return request(path, { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
}

function send<T>(method: string, path: string, body: unknown): Promise<T> {
  return request<T>(path, { method, headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
}

/** Books are named by their key, `<library>/<id>`, which is also their URL path. */
export const api = {
  books: () => request<Book[]>("/books"),
  uploadEpub: (file: File) =>
    request<Book>(`/books/upload?name=${encodeURIComponent(file.name)}`, {
      method: "POST",
      headers: { "Content-Type": "application/epub+zip" },
      body: file,
    }),
  exportBookNotesUrl: (key: string) => apiUrl(`/api/books/${key}/notes/export`),
  vocab: () => request<VocabEntry[]>("/vocab"),
  addVocab: (body: {
    term: string;
    lemma?: string;
    language?: string;
    reading?: string;
    meaning?: string;
    context?: string;
    book?: string;
    book_title?: string;
    seq?: number;
  }) => send<VocabEntry>("POST", "/vocab", body),
  deleteVocab: (id: number) => request<void>(`/vocab/${id}`, { method: "DELETE" }),
  exportVocabUrl: (format: "anki" | "csv" | "md") => apiUrl(`/api/vocab/export?format=${format}`),
  overrides: () => request<PronunciationOverride[]>("/overrides"),
  addOverride: (pattern: string, replacement: string) => send<PronunciationOverride>("POST", "/overrides", { pattern, replacement }),
  deleteOverride: (id: number) => request<void>(`/overrides/${id}`, { method: "DELETE" }),
  book: (key: string) => request<BookDetail>(`/books/${key}`),
  coverUrl: (key: string) => apiUrl(`/api/books/${key}/cover`),
  imageUrl: (key: string, path: string) => apiUrl(`/api/books/${key}/image?path=${encodeURIComponent(path)}`),
  outline: (key: string) => request<Outline>(`/books/${key}/outline`),
  chapter: (key: string, idx: number) => request<ChapterView>(`/books/${key}/chapters/${idx}`),
  clip: (key: string, seq: number) => request<Clip>(`/books/${key}/tts/${seq}`).then((c) => ({ ...c, url: apiUrl(c.url) })),
  saveProgress: (key: string, seq: number) => put(`/books/${key}/progress`, { seq }),
  saveBookRate: (key: string, rate: number | null) => put(`/books/${key}/rate`, { rate }),
  listening: () => request<Listening>("/listening"),
  /** `keepalive`, so the last minute still arrives when the page is closing. */
  addListened: (key: string, day: string, seconds: number) =>
    request<void>(`/books/${key}/listened`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ day, seconds }),
      keepalive: true,
    }),
  setListeningGoal: (minutes: number) => put("/listening/goal", { minutes }),
  settings: () => request<SettingsView>("/settings"),
  saveSettings: (s: Settings) => put("/settings", s),
  notes: (key: string) => request<Note[]>(`/books/${key}/notes`),
  addNote: (key: string, n: { seq: number; quote: string; note: string }) =>
    request<Note>(`/books/${key}/notes`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(n),
    }),
  updateNote: (noteId: number, note: string) =>
    request<void>(`/notes/${noteId}`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ note }),
    }),
  translate: (body: { text: string; context: string; book?: string; seq?: number }) =>
    request<Translation>("/translate", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    }),
  pregen: (key: string) => request<Pregen>(`/books/${key}/pregen`),
  pregenQueue: () => request<PregenQueue>("/pregen"),
  startPregen: (key: string) => request<Pregen>(`/books/${key}/pregen`, { method: "PUT" }),
  stopPregen: (key: string) => request<Pregen>(`/books/${key}/pregen`, { method: "DELETE" }),
  deleteNote: (noteId: number) => request<void>(`/notes/${noteId}`, { method: "DELETE" }),
  hpStatus: () => request<{ configured: boolean; pending: number }>("/hp/status"),
  hpLookup: (body: { book: string; seq: number; term: string }) =>
    request<HpLookup>("/hp/lookup", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    }),
  hpKnown: (body: { book: string; seq: number; term: string; known: boolean }) =>
    send<HpKnown>("POST", "/hp/known", body),
  hpMarks: (book: string, chapter: number) =>
    request<{ marks: Record<string, HpStatus> }>("/hp/marks", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ book, chapter }),
    }),
  hpReview: (book: string, chapter: number) =>
    request<{ words: HpWord[] }>(`/hp/review?book=${encodeURIComponent(book)}&chapter=${chapter}`),
  papers: () => request<Paper[]>("/papers"),
  paper: (key: string) => request<PaperDetail>(`/papers/${key}`),
  paperPdfUrl: (key: string) => apiUrl(`/api/papers/${key}/pdf`),
  savePaperPage: (key: string, page: number) => put(`/papers/${key}/progress`, { page }),
  paperNotes: (key: string) => request<PaperNote[]>(`/papers/${key}/notes`),
  addPaperNote: (key: string, n: { page: number; quote: string; note: string }) => send<PaperNote>("POST", `/papers/${key}/notes`, n),
  updatePaperNote: (id: number, note: string) => send<void>("PATCH", `/paper-notes/${id}`, { note }),
  deletePaperNote: (id: number) => request<void>(`/paper-notes/${id}`, { method: "DELETE" }),
  paperWords: (key: string) => request<PaperWord[]>(`/papers/${key}/words`),
  deletePaperWord: (key: string, term: string) => request<void>(`/papers/${key}/words/${encodeURIComponent(term)}`, { method: "DELETE" }),
  paperMarks: (key: string, text: string) => send<{ marks: Record<string, HpStatus> }>("POST", `/papers/${key}/marks`, { text }),
  paperLookup: (key: string, body: { page: number; term: string; sentence: string }) => send<HpLookup>("POST", `/papers/${key}/lookup`, body),
  paperKnown: (key: string, body: { page: number; term: string; sentence: string; known: boolean }) =>
    send<HpKnown>("POST", `/papers/${key}/known`, body),
  exportPaper: (key: string) => send<{ path: string }>("POST", `/papers/${key}/export`, {}),
  config: () => request<ConfigView>("/config"),
  saveConfig: (patch: ConfigPatch) =>
    request<ConfigView>("/config", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(patch),
    }),
  larkEngines: () => request<LarkEngine[]>("/config/lark/engines"),
  testService: (what: "gemini" | "openai_translate" | "tts_api" | "lark" | "happypath") =>
    request<TestResult>(`/config/test/${what}`, { method: "POST" }),
  previewVoice: (voice: string, lang: Lang) =>
    request<{ url: string }>("/tts/preview", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ voice, lang }),
    }).then((r) => ({ url: apiUrl(r.url) })),
  clearAudio: () => request<Cleared>("/cache/audio", { method: "DELETE" }),
  rescanLibrary: () => request<void>("/library/rescan", { method: "POST" }),
  libraries: () => request<LibrariesView>("/libraries"),
  addLibrary: (path: string, name = "") => send<LibrariesView>("POST", "/libraries", { path, name }),
  editLibrary: (id: string, edit: { name?: string; path?: string }) => send<LibrariesView>("PATCH", `/libraries/${id}`, edit),
  removeLibrary: (id: string) => request<LibrariesView>(`/libraries/${id}`, { method: "DELETE" }),
  // Auris Cloud, from a browser.
  login: (username: string, password: string, device: string) =>
    send<{ device_id: string }>("POST", "/auth/login", { username, password, device }),
  logout: () => request<void>("/auth/logout", { method: "POST" }),
  me: () => request<Me>("/auth/me"),
  changePassword: (old: string, next: string) => send<void>("POST", "/auth/password", { old, new: next }),
  devices: () => request<CloudDevice[]>("/auth/devices"),
  removeDevice: (id: string) => request<void>(`/auth/devices/${id}`, { method: "DELETE" }),
  // Admins only.
  users: () => request<CloudUser[]>("/users"),
  addUser: (username: string, password: string, admin: boolean) => send<void>("POST", "/users", { username, password, admin }),
  editUser: (id: number, edit: { password?: string; admin?: boolean }) => send<void>("PATCH", `/users/${id}`, edit),
  removeUser: (id: number) => request<void>(`/users/${id}`, { method: "DELETE" }),
  // The desktop app's sync with the cloud.
  syncStatus: () => request<SyncStatus>("/sync"),
  syncLogin: (url: string, username: string, password: string, device: string) =>
    send<SyncStatus>("POST", "/sync/login", { url, username, password, device }),
  syncLogout: () => request<void>("/sync", { method: "DELETE" }),
  syncNow: () => request<void>("/sync/now", { method: "POST" }),
  setCloudShelf: (key: string, wanted: boolean) => put(`/books/${key}/cloud`, { wanted }),
};
