import { api, type ChapterInfo, type ChapterView, type Outline } from "./api";

/** Stop after a deadline, or when playback leaves the given chapter. */
export type Sleep = null | { kind: "time"; until: number } | { kind: "chapter"; chapter: number };

export interface PlayerState {
  seq: number;
  playing: boolean;
  /** Waiting for audio of the current sentence. */
  loading: boolean;
  error: string | null;
  rate: number;
  sleep: Sleep;
}

const PREFETCH = 4;

/**
 * Sentence-by-sentence playback: each sentence is its own clip, fetched from
 * the server (which synthesizes and caches it) a few sentences ahead.
 */
export class Engine {
  readonly audio = new Audio();
  private state: PlayerState;
  private listeners = new Set<() => void>();
  private chapters = new Map<number, Promise<ChapterView>>();
  private speakable = new Map<number, number[]>();
  private clips = new Map<number, Promise<string>>();
  /** Bumped on every jump so stale async work can tell it lost the race. */
  private token = 0;
  private lastSaved = -1;

  constructor(
    readonly bookId: number,
    readonly outline: Outline,
    startSeq: number,
    rate: number,
  ) {
    this.state = { seq: startSeq, playing: false, loading: false, error: null, rate, sleep: null };
    this.audio.preload = "auto";
    this.audio.addEventListener("ended", () => void this.onEnded());
    this.audio.addEventListener("error", () => {
      if (this.state.playing) this.set({ error: "音频播放失败", loading: false });
    });
  }

  // --- external store for React -------------------------------------------

  subscribe = (fn: () => void) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };

  getState = () => this.state;

  private set(patch: Partial<PlayerState>) {
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((fn) => fn());
  }

  // --- text ----------------------------------------------------------------

  chapterIndexOf(seq: number): number {
    const chs = this.outline.chapters;
    let lo = 0;
    let hi = chs.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (chs[mid].first_seq <= seq) lo = mid;
      else hi = mid - 1;
    }
    return chs[lo]?.idx ?? 0;
  }

  chapterInfo(idx: number): ChapterInfo | undefined {
    return this.outline.chapters[idx];
  }

  loadChapter(idx: number): Promise<ChapterView> {
    let p = this.chapters.get(idx);
    if (!p) {
      p = api.chapter(this.bookId, idx).then((ch) => {
        this.speakable.set(
          idx,
          ch.paras.flatMap((para) => para.sentences.filter((s) => s.speak).map((s) => s.seq)),
        );
        return ch;
      });
      p.catch(() => this.chapters.delete(idx));
      this.chapters.set(idx, p);
    }
    return p;
  }

  /** The nearest sentence with something to say, searching forward (dir 1) or back (-1). */
  private async findSpeakable(from: number, dir: 1 | -1): Promise<number | null> {
    let idx = this.chapterIndexOf(from);
    while (idx >= 0 && idx < this.outline.chapters.length) {
      await this.loadChapter(idx);
      const list = this.speakable.get(idx) ?? [];
      const hit = dir === 1 ? list.find((s) => s >= from) : [...list].reverse().find((s) => s <= from);
      if (hit !== undefined) return hit;
      idx += dir;
    }
    return null;
  }

  // --- audio -----------------------------------------------------------------

  private clipUrl(seq: number): Promise<string> {
    let p = this.clips.get(seq);
    if (!p) {
      p = api.clip(this.bookId, seq).then((c) => c.url);
      p.catch(() => this.clips.delete(seq));
      this.clips.set(seq, p);
    }
    return p;
  }

  private async prefetch(seq: number) {
    let cur = seq;
    for (let i = 0; i < PREFETCH; i++) {
      const next = await this.findSpeakable(cur + 1, 1);
      if (next === null) return;
      // Warm the HTTP cache too, so the audio element starts instantly.
      this.clipUrl(next)
        .then((url) => fetch(url))
        .catch(() => undefined);
      cur = next;
    }
  }

  /** Jumps to `seq` (or the next speakable sentence after it) and plays. */
  async play(seq = this.state.seq) {
    const token = ++this.token;
    this.set({ playing: true, loading: true, error: null });
    try {
      const target = await this.findSpeakable(seq, 1);
      if (token !== this.token) return;
      if (target === null) {
        this.set({ playing: false, loading: false });
        return;
      }
      this.set({ seq: target });
      const url = await this.clipUrl(target);
      if (token !== this.token) return;
      this.audio.src = url;
      this.audio.playbackRate = this.state.rate;
      await this.audio.play();
      if (token !== this.token) return;
      this.set({ loading: false });
      this.saveProgress(target);
      void this.prefetch(target);
    } catch (e) {
      if (token !== this.token) return;
      this.set({ playing: false, loading: false, error: e instanceof Error ? e.message : String(e) });
    }
  }

  pause() {
    this.token++;
    this.audio.pause();
    this.set({ playing: false, loading: false });
    this.saveProgress(this.state.seq);
  }

  toggle() {
    if (this.state.playing) this.pause();
    else void this.play();
  }

  /** Moves the cursor without starting playback (if paused). */
  async seek(seq: number) {
    if (this.state.playing) return this.play(seq);
    const target = (await this.findSpeakable(seq, 1)) ?? seq;
    this.set({ seq: target, error: null });
    this.saveProgress(target);
  }

  setSleep(sleep: Sleep) {
    this.set({ sleep });
  }

  /** The sleep timer only takes effect between sentences, so a sentence is never cut off. */
  private async onEnded() {
    const sleep = this.state.sleep;
    if (sleep?.kind === "time" && Date.now() >= sleep.until) {
      this.set({ sleep: null });
      return this.pause();
    }
    const next = await this.findSpeakable(this.state.seq + 1, 1);
    if (next === null) return this.set({ playing: false });
    if (sleep?.kind === "chapter" && this.chapterIndexOf(next) !== sleep.chapter) {
      this.pause();
      this.set({ sleep: null, seq: next });
      this.saveProgress(next);
      return;
    }
    return this.play(next);
  }

  async advance(dir: 1 | -1) {
    const target = await this.findSpeakable(this.state.seq + dir, dir);
    if (target === null) {
      if (dir === 1) this.set({ playing: false });
      return;
    }
    return this.state.playing ? this.play(target) : this.seek(target);
  }

  jumpChapter(dir: 1 | -1) {
    const idx = this.chapterIndexOf(this.state.seq) + dir;
    const ch = this.outline.chapters[idx];
    if (ch) void this.seek(ch.first_seq);
  }

  /** Forgets fetched clip URLs (e.g. after a voice change) and restarts the current sentence. */
  resetVoices() {
    this.clips.clear();
    if (this.state.playing) void this.play(this.state.seq);
  }

  setRate(rate: number) {
    this.audio.playbackRate = rate;
    this.set({ rate });
  }

  private saveProgress(seq: number) {
    if (seq === this.lastSaved) return;
    this.lastSaved = seq;
    api.saveProgress(this.bookId, seq).catch(() => {
      this.lastSaved = -1;
    });
  }

  destroy() {
    this.token++;
    this.audio.pause();
    this.audio.removeAttribute("src");
    this.listeners.clear();
  }
}
