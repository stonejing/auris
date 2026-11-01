const FURIGANA_KEY = "auris.furigana";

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
