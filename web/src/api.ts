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
}

export interface SettingsView {
  settings: Settings;
  voices: Voice[];
  defaults: Record<Lang, string>;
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
};
