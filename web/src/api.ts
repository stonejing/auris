export type Lang = "zh" | "en" | "ja";

export interface Progress {
  book: number;
  seq: number;
  chapter: number;
  total: number;
  updated_at: string;
}

export interface Book {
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
}

export interface ChapterInfo {
  idx: number;
  title: string;
  first_seq: number;
  count: number;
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
}

export interface Para {
  kind: "heading" | "para";
  sentences: Sentence[];
}

export interface ChapterView {
  idx: number;
  paras: Para[];
}

export interface Clip {
  seq: number;
  url: string;
  voice: string;
  /** The narrator's pre-generated audio rather than the fast voice. */
  narrated: boolean;
}

/** Whole-book narration by the local CosyVoice service. */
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
  book: number;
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

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`/api${path}`, init);
  if (!res.ok) {
    let message = `${res.status} ${res.statusText}`;
    try {
      const body = (await res.json()) as { error?: string };
      if (body.error) message = body.error;
    } catch {
      // Not JSON; keep the status line.
    }
    throw new Error(message);
  }
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

function put(path: string, body: unknown): Promise<void> {
  return request(path, { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
}

export const api = {
  books: () => request<Book[]>("/books"),
  book: (id: number) => request<BookDetail>(`/books/${id}`),
  coverUrl: (id: number) => `/api/books/${id}/cover`,
  outline: (id: number) => request<Outline>(`/books/${id}/outline`),
  chapter: (id: number, idx: number) => request<ChapterView>(`/books/${id}/chapters/${idx}`),
  clip: (id: number, seq: number) => request<Clip>(`/books/${id}/tts/${seq}`),
  saveProgress: (id: number, seq: number) => put(`/books/${id}/progress`, { seq }),
  settings: () => request<SettingsView>("/settings"),
  saveSettings: (s: Settings) => put("/settings", s),
  notes: (id: number) => request<Note[]>(`/books/${id}/notes`),
  addNote: (id: number, n: { seq: number; quote: string; note: string }) =>
    request<Note>(`/books/${id}/notes`, {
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
  translate: (body: { text: string; context: string; book: number; seq: number }) =>
    request<Translation>("/translate", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    }),
  pregen: (id: number) => request<Pregen>(`/books/${id}/pregen`),
  startPregen: (id: number) => request<Pregen>(`/books/${id}/pregen`, { method: "PUT" }),
  stopPregen: (id: number) => request<Pregen>(`/books/${id}/pregen`, { method: "DELETE" }),
  deleteNote: (noteId: number) => request<void>(`/notes/${noteId}`, { method: "DELETE" }),
};
