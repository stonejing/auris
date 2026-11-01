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
}

export interface ChapterInfo {
  idx: number;
  title: string;
  first_seq: number;
  count: number;
  /** Depth in the table of contents: 0 top level, 1 a chapter inside a part, … */
  level: number;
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

/** Whole-book narration by CosyVoice, through the local Lark speech service. */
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
  style: string;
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

export interface Secret {
  configured: boolean;
  /** The key's last characters, e.g. "…KaUw". */
  hint: string | null;
}

export interface DirStats {
  files: number;
  bytes: number;
}

/** A Calibre library as Auris uses it. */
export interface LibraryInfo {
  id: string;
  name: string;
  path: string;
  /** `metadata.db` is there. */
  ok: boolean;
  books: number;
  importable: number;
}

export interface LibrariesView {
  libraries: LibraryInfo[];
  /** `AURIS_LIBRARY` is set, so edits are saved but not used. */
  overridden: boolean;
}

/** `config.json` as saved, plus what the settings page shows about it. */
export interface ConfigView {
  libraries: LibraryInfo[];
  calibre_dir: string | null;
  gemini: Secret;
  gemini_model: string;
  lark_url: string;
  narrator_voice: string;
  narrator_style: string;
  happypath: Secret;
  happypath_url: string;
  happypath_pending: number;
  lan: boolean;
  port: number;
  lan_urls: string[];
  config_path: string;
  data_dir: string;
  cache_dir: string;
  audio: DirStats;
  converted: DirStats;
  translations: number;
  restart_needed: boolean;
  version: string;
}

/** Fields to change; a key of `""` removes that service. */
export interface ConfigPatch {
  calibre_dir?: string;
  gemini_key?: string;
  gemini_model?: string;
  lark_url?: string;
  narrator_voice?: string;
  narrator_style?: string;
  happypath_key?: string;
  happypath_url?: string;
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

/**
 * The Auris server did not answer at all (restarting, or the dev proxy could
 * not reach it), as opposed to answering with an error. Worth retrying.
 */
export function serverDown(e: unknown): boolean {
  return e instanceof TypeError || (e instanceof Error && (e as Error & { down?: boolean }).down === true);
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`/api${path}`, init);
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
  book: (key: string) => request<BookDetail>(`/books/${key}`),
  coverUrl: (key: string) => `/api/books/${key}/cover`,
  imageUrl: (key: string, path: string) => `/api/books/${key}/image?path=${encodeURIComponent(path)}`,
  outline: (key: string) => request<Outline>(`/books/${key}/outline`),
  chapter: (key: string, idx: number) => request<ChapterView>(`/books/${key}/chapters/${idx}`),
  clip: (key: string, seq: number) => request<Clip>(`/books/${key}/tts/${seq}`),
  saveProgress: (key: string, seq: number) => put(`/books/${key}/progress`, { seq }),
  saveBookRate: (key: string, rate: number | null) => put(`/books/${key}/rate`, { rate }),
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
  translate: (body: { text: string; context: string; book: string; seq: number }) =>
    request<Translation>("/translate", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    }),
  pregen: (key: string) => request<Pregen>(`/books/${key}/pregen`),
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
  config: () => request<ConfigView>("/config"),
  saveConfig: (patch: ConfigPatch) =>
    request<ConfigView>("/config", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(patch),
    }),
  testService: (what: "gemini" | "lark" | "happypath") => request<TestResult>(`/config/test/${what}`, { method: "POST" }),
  previewVoice: (voice: string, lang: Lang) =>
    request<{ url: string }>("/tts/preview", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ voice, lang }),
    }),
  clearAudio: () => request<Cleared>("/cache/audio", { method: "DELETE" }),
  clearConverted: () => request<Cleared>("/cache/converted", { method: "DELETE" }),
  rescanLibrary: () => request<void>("/library/rescan", { method: "POST" }),
  libraries: () => request<LibrariesView>("/libraries"),
  addLibrary: (path: string, name = "") => send<LibrariesView>("POST", "/libraries", { path, name }),
  editLibrary: (id: string, edit: { name?: string; path?: string }) => send<LibrariesView>("PATCH", `/libraries/${id}`, edit),
  removeLibrary: (id: string) => request<LibrariesView>(`/libraries/${id}`, { method: "DELETE" }),
};
