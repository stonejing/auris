<p align="center">
  <img src="site/public/favicon.svg" alt="Auris Logo" width="76" height="76" />
</p>

<h1 align="center">Auris</h1>

<p align="center">
  <strong>Turn your own e-book library into a studio-grade audiobook &amp; language-learning reader.</strong><br/>
  Clean EPUB text-to-speech with word-level highlighting, open TTS APIs, vocabulary memory loop, and cross-device sync.
</p>

<p align="center">
  <a href="https://github.com/stonejing/auris/releases/latest"><img src="https://img.shields.io/github/v/release/stonejing/auris?style=flat-square&color=b4532a" alt="Latest Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-blue?style=flat-square" alt="License" /></a>
  <img src="https://img.shields.io/badge/stack-Rust%20%2B%20Tauri%20%2B%20React%20%2B%20SwiftUI-2b2520?style=flat-square" alt="Tech Stack" />
  <a href="https://auris.stonejing.com"><img src="https://img.shields.io/badge/website-auris.stonejing.com-8a7d6f?style=flat-square" alt="Website" /></a>
</p>

<p align="center">
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <img src="docs/assets/library.png" alt="Auris Library View" width="920" />
</p>

---

## Why Auris?

Most e-book readers treat text-to-speech as an afterthought—reading page numbers, `[1]` footnote markers, URLs, and broken PDF line wraps straight into your ears. Meanwhile, audiobook apps lock you out of highlighting, looking up foreign words, or exporting your notes.

**Auris** is built from the ground up in Rust to bridge **deep reading**, **natural listening**, and **active language acquisition**:

- **Zero Lock-in & Zero Setup Friction**: Drag and drop any `.epub` file directly, point to any local EPUB folder, or connect your existing **Calibre** libraries (strictly read-only—Auris never modifies your `metadata.db`).
- **Broadcast-Clean Text Pipeline**: Strips headers, footers, footnote numbers, decorative dividers, and boilerplate; normalizes numbers, abbreviations, and line breaks across **Chinese, English, and Japanese** before a single word hits TTS.
- **Open & Flexible TTS Engine**: Start listening in seconds with free built-in **Edge Neural voices** (with word-level highlighting), plug in **any OpenAI-compatible TTS API** (OpenAI, SiliconFlow, Kokoro-FastAPI, Fish Audio, GPT-SoVITS, etc.), or run whole-book GPU voice cloning via **Lark**.
- **Built for Language Learners**: Deep two-way workflow with **Happy Path** spaced repetition (auto-underlining unlearned words per chapter, one-click lookup & "I know this"), plus a **built-in Vocabulary Book with 1-click Anki (`.tsv`) / CSV / Markdown export** so everyone gets a complete memory loop out of the box.
- **Knowledge & Academic Workflow**: Read Zotero PDF papers with automatic Obsidian Markdown note sync, export EPUB highlights to Markdown, and customize reading themes, fonts, and pronunciation overrides.

---

## Feature Tour

### 1. Listen & Read in Sync — With Notes Export
Sentence- and word-level highlighting follows the voice smoothly. Click any sentence to jump playback, set a sleep timer (15 / 30 / 60 min or end-of-chapter), take contextual highlights & notes, and export them to Obsidian-ready Markdown in one click.

<p align="center">
  <img src="docs/assets/player-en.png" alt="Auris Reader with Notes and Highlighting" width="880" />
</p>

### 2. Immersive Multilingual Reading (CN / EN / JP) & Custom Themes
Switch effortlessly between **Warm Paper**, **Sepia**, **Dark**, and **System** themes with adjustable typography. Japanese books automatically receive dictionary-powered **Furigana** ruby annotations over kanji (preserving author-provided readings whenever present).

<p align="center">
  <img src="docs/assets/player-ja-dark.png" alt="Auris Dark Mode with Japanese Furigana" width="880" />
</p>

### 3. Vocabulary Memory Loop: Happy Path + Built-in Vocab Book & Anki Export
Reading foreign books shouldn't break your flow—or let new words vanish tomorrow:
- **Deep Integration with Happy Path**: Connect your Happy Path instance to underline unlearned words across entire chapters, tap any English or Japanese word to see its definition and auto-queue it for spaced repetition, mark words as *"I know this"* (with inflection/lemma normalization & undo), and review chapter lookups offline-safe.
- **Standalone Built-in Vocab Book**: Don't use Happy Path yet? Save words with IPA/kana readings, definitions, and the exact book sentence directly into Auris, then export to **Anki (`.tsv`)**, **CSV**, or **Markdown** anytime.

<p align="center">
  <img src="docs/assets/vocab.png" alt="Auris Built-in Vocabulary Book with Anki Export" width="880" />
</p>

### 4. Bring Your Own TTS API & Pronunciation Dictionary
Never get stuck with one voice provider. Configure any OpenAI-compatible `/v1/audio/speech` service right from Settings with one-click presets, and fix mispronounced polyphonic characters or character names with custom pronunciation overrides.

<p align="center">
  <img src="docs/assets/settings-tts.png" alt="Auris Open TTS API and Pronunciation Overrides" width="880" />
</p>

### 5. Continue Anywhere: Desktop, Web, LAN & Native iOS
Start a book on your PC, keep listening on your phone over LAN or self-hosted **Auris Cloud**, with lock-screen & headphone controls on the native SwiftUI iOS app and automatic progress/notes sync.

<p align="center">
  <img src="docs/assets/mobile-library.webp" alt="Mobile Library" width="230" />
  &nbsp;&nbsp;&nbsp;
  <img src="docs/assets/mobile-player.webp" alt="Mobile Player" width="230" />
</p>

---

## 1-Minute Quick Start

### Option A: Desktop App (Windows)
1. Download `Auris_<version>_x64-setup.exe` from [GitHub Releases](https://github.com/stonejing/auris/releases/latest) and run the installer.
2. **Drag & drop any `.epub` file** onto the window (or click **`+ 导入 EPUB`**), or add an existing Calibre / EPUB folder in **Settings → Library**.
3. Open a book and press **`Space`** — free Edge Neural voices work immediately with zero configuration!

### Option B: Run from Source (Windows / macOS / Linux)
Requires [Rust](https://rustup.rs/) (stable) and [Node.js](https://nodejs.org/) 20+.

```bash
# 1. Build the React frontend
cd web && npm install && npm run build && cd ..

# 2. Launch the Tauri desktop app (embedded server + native window)
cargo run -p auris-desktop

# Or run headless server only, then open http://127.0.0.1:7341 in any browser
cargo run -p auris-server
```

---

## Open TTS & AI Translation Providers

All providers can be configured directly in the **Settings UI** (with live connection testing & voice preview) or via `%APPDATA%/auris/config.json` (Linux: `~/.config/auris/config.json`, macOS: `~/Library/Application Support/auris/config.json`).

### Supported TTS Providers

| Provider | Highlights | Example Base URL | Example Model |
|---|---|---|---|
| **Edge TTS** *(built-in)* | Free, word-level highlighting, CN/EN/JP auto-switch | Built-in | Neural Voices |
| **OpenAI TTS** | Natural multilingual voices + delivery instructions | `https://api.openai.com/v1` | `gpt-4o-mini-tts` / `tts-1` |
| **SiliconFlow** | Fast cloud CosyVoice2 / Fish Speech | `https://api.siliconflow.cn/v1` | `FunAudioLLM/CosyVoice2-0.5B` |
| **Kokoro-FastAPI** | 100% local, fast CPU/GPU, zero API cost | `http://127.0.0.1:8880/v1` | `kokoro` |
| **Fish Audio / GPT-SoVITS** | OpenAI-compatible voice cloning bridges | Custom endpoint | Custom model |
| **Lark** *(optional)* | Background whole-book GPU narration (CosyVoice / Qwen3-TTS / MOSS-Nano) | `http://127.0.0.1:9233` | Local GPU |

### Example `config.json`

```json
{
  "libraries": [
    { "id": "books", "name": "My EPUBs", "path": "/path/to/epub-or-calibre-folder" }
  ],
  "openai_tts": {
    "url": "https://api.openai.com/v1",
    "key": "sk-...",
    "model": "gpt-4o-mini-tts",
    "voices": ["alloy", "nova", "shimmer"],
    "instructions": "Speak calmly and warmly like an audiobook narrator"
  },
  "translate_provider": "openai",
  "openai_translate": {
    "url": "https://api.deepseek.com/v1",
    "key": "sk-...",
    "model": "deepseek-chat"
  },
  "happypath": {
    "url": "https://your-happypath-host/api/v1",
    "key": "hp_..."
  }
}
```

> **Note**: Google Gemini (`"gemini": { "key": "...", "model": "gemini-3.1-flash-lite" }`) and local Ollama (`"url": "http://127.0.0.1:11434/v1"`, empty key) are also natively supported for in-context translation!

<details>
<summary><strong>Environment Variables Reference</strong></summary>

| Variable | Description |
|---|---|
| `AURIS_LIBRARY` | Override library path (Calibre library or plain EPUB folder) |
| `AURIS_BIND` / `AURIS_PORT` | Listen address & port (default `127.0.0.1` / `7341`; set `0.0.0.0` for LAN access) |
| `AURIS_TTS_URL` / `AURIS_TTS_KEY` / `AURIS_TTS_MODEL` / `AURIS_TTS_VOICES` | OpenAI-compatible TTS API settings |
| `AURIS_LLM_URL` / `AURIS_LLM_KEY` / `AURIS_LLM_MODEL` | OpenAI-compatible Chat LLM for translation |
| `AURIS_GEMINI_KEY` / `AURIS_GEMINI_MODEL` | Google Gemini API for translation |
| `AURIS_HAPPYPATH_URL` / `AURIS_HAPPYPATH_KEY` | Happy Path spaced-repetition integration |
| `AURIS_LARK_URL` | Local Lark GPU voice service URL (default `http://127.0.0.1:9233`) |
| `AURIS_DATA_DIR` / `AURIS_CACHE_DIR` | Custom database/config and audio cache directories |

</details>

---

## How Auris Compares

Choosing the right open-source tool saves time. Here is an honest look at where Auris shines—and when another project might fit better:

| Feature | **Auris** | Calibre-Web | Audiobookshelf | Koodo Reader |
|---|---|---|---|---|
| **Primary Focus** | EPUB → Clean Audiobook + Language Learning | Web Calibre Library | Pre-recorded Audio/Podcasts | E-book Reader |
| **Broadcast Text Cleaning (CN/EN/JP)** | Built-in Rust pipeline | — | — | Basic |
| **Word-Level TTS Highlighting** | Yes | — | — | Limited |
| **OpenAI-Compatible TTS & GPU Cloning** | Yes (Edge / API / Lark) | — | — | Basic |
| **Vocabulary Memory Loop (Happy Path / Anki)** | Native + Anki Export | — | — | — |
| **Japanese Auto-Furigana** | Built-in (`lindera`) | — | — | — |
| **Zotero PDF + Obsidian Sync** | Built-in | — | — | — |
| **Best When You Want...** | Deep reading, listening & language acquisition | Sharing a massive Calibre catalog | Managing existing MP3/M4B audiobooks | Broad format support (PDF/DJVU/FB2) |

---

## Self-Hosting Auris Cloud (Docker Compose)

Sync your shelf, reading progress, notes, and pre-generated narrations across desktop, browser, and iOS in 3 minutes:

```bash
# 1. Start PostgreSQL + Auris Cloud
POSTGRES_PASSWORD=your_strong_password docker compose up -d

# 2. Create your first admin account
echo "your_admin_password" | docker compose exec -T auris-cloud auris-cloud add-user admin --admin
```

Then open `http://localhost:18097` or log in under **Settings → Cloud Sync** in the desktop app. See [docs/sync-design.md](docs/sync-design.md) for reverse-proxy and production tuning details.

---

## Architecture & Reusable Modules (For Developers)

```mermaid
flowchart LR
    Sources["EPUB Files / Folders / Calibre (RO) / Zotero (RO)"] --> Core["auris-core (Rust)\nEPUB Parser · Text Cleaner · Furigana · SQLite"]
    Core --> Server["auris-server (axum API)"]
    Core --> TTS["TTS Layer\nEdge · OpenAI-Compat API · Lark GPU"]
    Server --> Desktop["Tauri Desktop + React Web UI"]
    Server --> HP["Happy Path / Built-in Vocab & Anki"]
    Server --> Obsidian["Obsidian Markdown Export"]
    Server <--> Cloud["auris-cloud (PostgreSQL Sync)"]
    Cloud <--> iOS["Native SwiftUI iOS App"]
```

Building your own TTS or reading tool? Feel free to study or reuse the core modules in [`crates/core/src/`](crates/core/src/):
- [`clean.rs`](crates/core/src/clean.rs) — Multi-pass CN/EN/JP text normalization, footnote/header removal, and natural sentence splitting.
- [`tts.rs`](crates/core/src/tts.rs) — Content-addressed audio caching, coalesced synthesis, OpenAI-compatible TTS client, and `align_words` UTF-16 word-boundary alignment.
- [`furigana.rs`](crates/core/src/furigana.rs) — Offline Japanese kanji-to-kana alignment powered by embedded IPADIC (`lindera`).
- [`happypath.rs`](crates/core/src/happypath.rs) — Inflection lemmatization, stopword filtering, and offline-resilient vocabulary sync client.

Inspect how Auris cleans any real EPUB right from the CLI:
```bash
cargo run --release -p auris-core --example dump -- "<library-path>" [book_id]
```

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Space` | Play / Pause |
| `←` / `→` | Previous / Next sentence |
| `PageUp` / `PageDown` | Previous / Next chapter |
| `Esc` | Close menus & translation cards |

---

## Roadmap

- [x] Direct EPUB drag-and-drop & plain folder libraries (no Calibre required)
- [x] OpenAI-compatible TTS API (OpenAI, SiliconFlow, Kokoro-FastAPI, Fish Audio, etc.)
- [x] OpenAI-compatible LLM translation (DeepSeek, OpenAI, Ollama) alongside Gemini
- [x] Reading themes (Light / Sepia / Dark), typography controls & pronunciation overrides
- [x] Built-in Vocabulary Book + 1-click Anki / CSV / Markdown export + EPUB notes export
- [x] Docker Compose one-click self-hosting for Auris Cloud
- [ ] Happy Path lookup & vocabulary marks on Web Cloud & iOS
- [ ] Export whole-book narration to chaptered `.m4b` audiobooks
- [ ] Full-text search across library (`FTS5`) & Happy Path reverse jump-to-passage
- [ ] Pre-built macOS & Linux desktop releases in GitHub Actions

---

## Contributing & License

Contributions, bug reports, and ideas are warmly welcome—see [CONTRIBUTING.md](CONTRIBUTING.md) to get started!

Licensed under the **[GNU General Public License v3.0](LICENSE)**.
