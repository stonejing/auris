# Contributing to Auris

Thank you for your interest in contributing to **Auris**! Whether you are fixing a text-cleaning edge case, adding a new TTS provider, polishing the reading UI, or improving documentation, contributions of all sizes are warmly welcome.

## Development Setup

### Prerequisites
- **Rust** (stable toolchain)
- **Node.js** 20+ (for the React + Vite web UI)

### Running Locally
```bash
# 1. Install frontend dependencies
cd web && npm install

# 2. Terminal 1: start the Rust backend (http://127.0.0.1:7341)
cargo run -p auris-server

# 3. Terminal 2: start Vite dev server with HMR (http://localhost:5341)
cd web && npm run dev
```

On Windows, you can also run `.\dev.ps1` (browser mode) or `.\dev.ps1 -Desktop` (Tauri desktop window with hot reload).

## Testing & Verification

Before opening a pull request, please make sure both backend tests and frontend type-checking pass:

```bash
# Rust tests (core text cleaner, EPUB parser, Furigana, Happy Path, TTS, store, server)
cargo test -p auris-core -p auris-proto -p auris-server

# Frontend type check & production build
cd web && npm run build
```

To inspect how Auris cleans a real EPUB file:
```bash
cargo run --release -p auris-core --example dump -- "<library-path>" [book_id]
```

## Areas Where Help Is Especially Welcome
- **macOS & Linux desktop builds** in `.github/workflows/build.yml`
- **EPUB cleaning rules & test cases** for tricky layouts, footnotes, and multilingual books (`crates/core/src/clean.rs`)
- **TTS & LLM provider integrations** and streaming optimizations
- **iOS & Cloud parity** (bringing Happy Path vocabulary lookup and reading themes to web/mobile)
- **Translations & documentation**

## Pull Request Guidelines
1. Keep PRs focused on a single feature or bug fix.
2. Add unit tests for changes in `crates/core` (especially EPUB parsing and text cleaning).
3. Avoid committing personal paths, API keys, or local database files.
