const FURIGANA_KEY = "auris.furigana";
const THEME_KEY = "auris.theme";
const FONT_SIZE_KEY = "auris.fontSize";
const LINE_HEIGHT_KEY = "auris.lineHeight";
const FONT_FAMILY_KEY = "auris.fontFamily";

export type Theme = "auto" | "light" | "sepia" | "dark";
export type ReaderFont = "serif" | "sans";

/** Whether to show kana readings over the kanji of Japanese text (a per-device preference). */
export function furiganaEnabled(): boolean {
  try {
    return localStorage.getItem(FURIGANA_KEY) !== "off";
  } catch {
    return true;
  }
}

export function setFuriganaEnabled(on: boolean) {
  try {
    localStorage.setItem(FURIGANA_KEY, on ? "on" : "off");
  } catch {
    // Storage unavailable; the preference just won't stick.
  }
}

export function getTheme(): Theme {
  try {
    const v = localStorage.getItem(THEME_KEY);
    if (v === "light" || v === "sepia" || v === "dark") return v;
  } catch {
    // ignore
  }
  return "auto";
}

export function setTheme(theme: Theme) {
  try {
    localStorage.setItem(THEME_KEY, theme);
  } catch {
    // ignore
  }
  applyReaderPrefs();
}

export function getFontSize(): number {
  try {
    const n = Number(localStorage.getItem(FONT_SIZE_KEY));
    if (Number.isFinite(n) && n >= 15 && n <= 26) return n;
  } catch {
    // ignore
  }
  return 19;
}

export function setFontSize(size: number) {
  try {
    localStorage.setItem(FONT_SIZE_KEY, String(size));
  } catch {
    // ignore
  }
  applyReaderPrefs();
}

export function getLineHeight(): number {
  try {
    const n = Number(localStorage.getItem(LINE_HEIGHT_KEY));
    if (Number.isFinite(n) && n >= 1.5 && n <= 2.3) return n;
  } catch {
    // ignore
  }
  return 1.95;
}

export function setLineHeight(lh: number) {
  try {
    localStorage.setItem(LINE_HEIGHT_KEY, String(lh));
  } catch {
    // ignore
  }
  applyReaderPrefs();
}

export function getReaderFont(): ReaderFont {
  try {
    return localStorage.getItem(FONT_FAMILY_KEY) === "sans" ? "sans" : "serif";
  } catch {
    return "serif";
  }
}

export function setReaderFont(font: ReaderFont) {
  try {
    localStorage.setItem(FONT_FAMILY_KEY, font);
  } catch {
    // ignore
  }
  applyReaderPrefs();
}

/** Applies theme and reader typography CSS custom properties to the root element. */
export function applyReaderPrefs() {
  const root = document.documentElement;
  const theme = getTheme();
  if (theme === "auto") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", theme);
  root.style.setProperty("--reader-size", `${getFontSize()}px`);
  root.style.setProperty("--reader-lh", String(getLineHeight()));
  root.style.setProperty("--reader-font", getReaderFont() === "sans" ? "var(--sans)" : "var(--serif)");
}
