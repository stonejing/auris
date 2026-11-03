import { api, apiFetch, type ChapterInfo, type ChapterView, type Clip, type Lang, type Outline, type WordSpan } from "./api";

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

/** The word being spoken: a character range in sentence `seq`. */
export interface SpokenWord {
  seq: number;
  from: number;
  to: number;
}

/** Sentences fetched ahead of the one playing, all at once: Edge is quick. */
const PREFETCH = 4;
/**
 * Lark voices take seconds a sentence on the GPU, so they are made further
 * ahead, one after another: Lark does them in turn anyway, and a dozen open
 * requests would take up every connection the browser allows the server.
 */
const LARK_PREFETCH = 12;
/** How often the spoken word is checked against the audio position. */
const WORD_TICK_MS = 50;
/** Pausing turns the voice down over this long instead of cutting it off. */
const FADE_MS = 400;
/** A clip that takes longer than this to start shows the loading spinner. */
const LOADING_DELAY_MS = 250;
/** How far a resume steps back, in seconds. */
const RESUME_BACK_S = 0.3;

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
  private sentences = new Map<number, { text: string; lang: Lang }>();
  private clips = new Map<number, Promise<Clip>>();
  private wordListeners = new Set<(w: SpokenWord | null) => void>();
  /** The sentence playing now and its word timings (null: estimate them). */
  private timing: { seq: number; words: WordSpan[] | null } | null = null;
  private word: SpokenWord | null = null;
  private wordTimer: number | undefined;
  /** Bumped on every jump so stale async work can tell it lost the race. */
  private token = 0;
  private lastSaved = -1;
  /** The voice of the clip playing now, which sets how far ahead to fetch. */
  private voice = "";
  private fadeTimer: number | undefined;

  constructor(
    readonly bookKey: string,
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

  /** Follows the word being spoken; called only when it changes. */
  onWord(fn: (w: SpokenWord | null) => void) {
    this.wordListeners.add(fn);
    fn(this.word);
    return () => {
      this.wordListeners.delete(fn);
    };
  }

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
      p = api.chapter(this.bookKey, idx).then((ch) => {
        this.speakable.set(
          idx,
          ch.paras.flatMap((para) => para.sentences.filter((s) => s.speak).map((s) => s.seq)),
        );
        for (const para of ch.paras) for (const s of para.sentences) this.sentences.set(s.seq, { text: s.text, lang: s.lang });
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

  private clip(seq: number): Promise<Clip> {
    let p = this.clips.get(seq);
    if (!p) {
      p = api.clip(this.bookKey, seq);
      p.catch(() => this.clips.delete(seq));
      this.clips.set(seq, p);
    }
    return p;
  }

  private async prefetch(seq: number) {
    const token = this.token;
    const lark = this.voice.startsWith("lark:");
    let cur = seq;
    for (let i = 0; i < (lark ? LARK_PREFETCH : PREFETCH); i++) {
      const next = await this.findSpeakable(cur + 1, 1);
      // A jump or the next sentence starts a fresh run from there.
      if (next === null || token !== this.token) return;
      // Warm the HTTP cache too, so the audio element starts instantly.
      const clip = this.clip(next);
      const warmed = clip.then((c) => apiFetch(c.url));
      if (lark) {
        try {
          await warmed;
        } catch {
          return;
        }
      } else {
        warmed.catch(() => undefined);
      }
      cur = next;
    }
  }

  /** Jumps to `seq` (or the next speakable sentence after it) and plays. */
  /** Plays from sentence `seq`; with no `seq`, carries on from where it was paused. */
  async play(at?: number) {
    if (at === undefined && this.resume()) return;
    const seq = at ?? this.state.seq;
    const token = ++this.token;
    this.set({ playing: true, error: null });
    // A prefetched clip starts at once; only a slow one shows the spinner, so
    // the button does not flicker between sentences.
    let started = false;
    const slow = window.setTimeout(() => {
      if (token === this.token && !started) this.set({ loading: true });
    }, LOADING_DELAY_MS);
    try {
      const target = await this.findSpeakable(seq, 1);
      if (token !== this.token) return;
      if (target === null) {
        this.set({ playing: false, loading: false });
        return;
      }
      this.set({ seq: target });
      this.stopWords();
      const clip = await this.clip(target);
      if (token !== this.token) return;
      this.cancelFade();
      this.audio.src = clip.url;
      this.audio.playbackRate = this.state.rate;
      await this.audio.play();
      if (token !== this.token) return;
      this.set({ loading: false });
      this.voice = clip.voice;
      this.timing = { seq: target, words: clip.words.length ? clip.words : null };
      this.followWords();
      this.saveProgress(target);
      void this.prefetch(target);
    } catch (e) {
      if (token !== this.token) return;
      this.set({ playing: false, loading: false, error: e instanceof Error ? e.message : String(e) });
    } finally {
      started = true;
      window.clearTimeout(slow);
    }
  }

  /**
   * Continues the paused sentence mid-way instead of starting it over. Only
   * when the audio still holds that sentence (not after a seek or a voice change).
   */
  private resume(): boolean {
    const audio = this.audio;
    if (this.state.playing || this.timing?.seq !== this.state.seq || !audio.src || audio.ended || audio.currentTime === 0) {
      return false;
    }
    const token = ++this.token;
    this.cancelFade();
    // A moment back, so the word cut off by the pause is heard whole.
    audio.currentTime = Math.max(0, audio.currentTime - RESUME_BACK_S);
    this.set({ playing: true, loading: false, error: null });
    audio.play().then(
      () => {
        if (token === this.token) this.followWords();
      },
      () => {
        // The browser refused (autoplay rules, a lost clip): start the sentence afresh.
        if (token === this.token) void this.play(this.state.seq);
      },
    );
    return true;
  }

  pause() {
    this.token++;
    // The word stays marked where the voice stopped.
    window.clearInterval(this.wordTimer);
    this.fadeOut();
    this.set({ playing: false, loading: false });
    this.saveProgress(this.state.seq);
  }

  /** Lowers the volume to nothing, then pauses; restores it for the next play. */
  private fadeOut() {
    const audio = this.audio;
    this.cancelFade();
    // iOS ignores `volume`, and timers barely run in a hidden page: stop at once there.
    if (audio.paused || audio.ended || document.hidden || !volumeWorks(audio)) {
      audio.pause();
      return;
    }
    const start = performance.now();
    const step = () => {
      const t = (performance.now() - start) / FADE_MS;
      if (t >= 1) {
        this.cancelFade();
        audio.pause();
        return;
      }
      // Ease out, so the drop sounds even rather than sudden at the end.
      audio.volume = (1 - t) * (1 - t);
      this.fadeTimer = window.setTimeout(step, 16);
    };
    step();
  }

  private cancelFade() {
    window.clearTimeout(this.fadeTimer);
    this.fadeTimer = undefined;
    this.audio.volume = 1;
  }

  toggle() {
    if (this.state.playing) this.pause();
    else void this.play();
  }

  /** Moves the cursor without starting playback (if paused). */
  async seek(seq: number) {
    if (this.state.playing) return this.play(seq);
    const target = (await this.findSpeakable(seq, 1)) ?? seq;
    this.stopWords();
    this.set({ seq: target, error: null });
    this.saveProgress(target);
  }

  setSleep(sleep: Sleep) {
    this.set({ sleep });
  }

  /** The sleep timer only takes effect between sentences, so a sentence is never cut off. */
  private async onEnded() {
    // The sentence ran out while a pause was fading it.
    if (!this.state.playing) return;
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
    // Paused: the next play starts over in the new voice rather than resuming the old one.
    else this.timing = null;
  }

  setRate(rate: number) {
    this.audio.playbackRate = rate;
    this.set({ rate });
  }

  private saveProgress(seq: number) {
    if (seq === this.lastSaved) return;
    this.lastSaved = seq;
    api.saveProgress(this.bookKey, seq).catch(() => {
      this.lastSaved = -1;
    });
  }

  // --- the word being spoken ---------------------------------------------------

  /**
   * Checks the audio position often and reports when the word changes. A timer
   * rather than animation frames, which stop whenever the page is not painted.
   */
  private followWords() {
    window.clearInterval(this.wordTimer);
    this.wordTimer = window.setInterval(() => {
      const timing = this.timing;
      if (!timing || !this.state.playing) return;
      const words = timing.words ?? this.estimateWords(timing.seq);
      if (words) {
        const ms = this.audio.currentTime * 1000;
        let hit: WordSpan | undefined;
        for (const w of words) {
          if (w[0] > ms) break;
          hit = w;
        }
        this.setWord(hit ? { seq: timing.seq, from: hit[2], to: hit[3] } : null);
      }
    }, WORD_TICK_MS);
  }

  private stopWords() {
    window.clearInterval(this.wordTimer);
    this.timing = null;
    this.setWord(null);
  }

  private setWord(w: SpokenWord | null) {
    const cur = this.word;
    if (cur === w || (cur && w && cur.seq === w.seq && cur.from === w.from && cur.to === w.to)) return;
    this.word = w;
    this.wordListeners.forEach((fn) => fn(w));
  }

  /**
   * For clips without word timings (the narrator does not report them): spread
   * the words over the clip by their length. Rough, but it keeps pace.
   */
  private estimateWords(seq: number): WordSpan[] | null {
    const sentence = this.sentences.get(seq);
    const duration = this.audio.duration * 1000;
    if (!sentence || !Number.isFinite(duration) || duration <= 0) return null;
    const pattern = sentence.lang === "en" ? /[A-Za-z0-9][A-Za-z0-9'’-]*/g : /[A-Za-z0-9]+|[\p{L}\p{N}]/gu;
    const tokens = [...sentence.text.matchAll(pattern)].map((m) => [m.index ?? 0, (m.index ?? 0) + m[0].length]);
    const total = tokens.reduce((n, [a, b]) => n + (b - a), 0);
    if (total === 0) return null;
    let done = 0;
    const words = tokens.map(([a, b]): WordSpan => {
      const start = (done / total) * duration;
      done += b - a;
      return [start, (done / total) * duration, a, b];
    });
    // Found again every frame otherwise; the duration does not change for this clip.
    if (this.timing?.seq === seq) this.timing.words = words;
    return words;
  }

  destroy() {
    this.token++;
    this.stopWords();
    this.wordListeners.clear();
    this.cancelFade();
    this.audio.pause();
    this.audio.removeAttribute("src");
    this.listeners.clear();
  }
}

function volumeWorks(audio: HTMLAudioElement): boolean {
  const before = audio.volume;
  audio.volume = before === 0.5 ? 0.25 : 0.5;
  const works = audio.volume !== before;
  audio.volume = before;
  return works;
}
