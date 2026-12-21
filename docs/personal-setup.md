# Personal Development & Deployment Notes

> This file preserves the author's personal environment, release workflow, and local service notes (moved out of the main README to keep the public documentation clean and approachable).

## Local Lark Voice Service

- Repository path: `../lark` (`D:\Code\project\lark`), default URL `http://127.0.0.1:9233`.
- Normally runs via Windows Task Scheduler task `Lark`; start manually with `D:\Code\project\lark\start.ps1`.
- When Lark is stopped, Edge TTS and OpenAI-compatible TTS APIs continue to work normally; whole-book background narration pauses and resumes automatically once Lark comes back online.

## Release Workflow

Builds and releases run on GitHub ([stonejing/auris](https://github.com/stonejing/auris)); `git.forgotway.com` is a mirror only.

1. Bump the version in three places (must match the Git tag or CI fails):
   - `Cargo.toml` (workspace)
   - `src-tauri/tauri.conf.json`
   - `web/package.json`
2. Commit, tag, and push:
   ```bash
   git tag v<version>
   git push github master v<version>
   ```
3. `.github/workflows/build.yml` runs tests, builds `web/dist`, packages the NSIS installer with `@tauri-apps/cli`, generates `.sha256`, and publishes to GitHub Releases.
4. `.github/workflows/cloud.yml` deploys Auris Cloud to `oracle-test` and publishes the website/web app to Cloudflare Pages (secrets documented in `docs/sync-design.md` §12).
