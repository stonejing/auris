# Auris

个人听书系统：读取 Calibre 书库，把 EPUB 清洗成适合朗读的句子，用 TTS 逐句朗读，并高亮当前句。设计见 [docs/design.md](docs/design.md)。

- 官网：https://auris.forgotway.com
- 下载：到 [Releases](https://github.com/stonejing/auris/releases/latest) 下载 `Auris_<版本>_x64-setup.exe`，双击安装。旁边的 `.sha256` 是校验和。

## 语音

- 快速语音：边听边生成。默认是 Edge 在线音色，Auris 直接连 Edge 的朗读服务（要联网，不需要 Lark），带逐词时间戳用来高亮；也可以选「Lark · 模型 · 声音」，由 Lark 在显卡上现场合成（只高亮整句，MOSS-Nano 最快，CosyVoice 一般跟不上实时）；
- 精品朗读：克隆音色，由本机共享的语音服务 [Lark](../lark)（`D:\Code\project\lark`，默认地址 `http://127.0.0.1:9233`）在显卡上合成（`POST /tts`），在后台为整本书预先生成。模型可以在设置页选 Lark 里的任意一个（CosyVoice、Qwen3-TTS、MOSS-Nano，`GET /engines`），不选就跟随 Lark 的默认模型；换模型后会重新生成。声音名是 Lark `voices\` 文件夹里的名字（`GET /voices`）。登录 Auris Cloud 后，预生成队列里的书已经生成的句子会转成 MP3 在后台上传，网页版和 iOS 也能听到；其他 Lark 语音只留在本机。

Lark 的安装、模型下载和开机自启见它自己的 README；平时它由任务计划程序里的 `Lark` 任务在后台运行，没在跑时手动运行 `D:\Code\project\lark\start.ps1`。Lark 没启动时 Edge 语音照常可用，只是精品朗读的后台预生成会暂停，等它启动后自动继续。设置页「语音服务」里可以改地址、精品朗读的模型、声音和语气，并测试连接。

## 运行

```bash
cd web && npm install && npm run build   # 构建界面（改了前端才需要）
cargo run -p auris-desktop               # 桌面应用（内置服务 + 窗口）
cargo run -p auris-server                # 或者只跑服务，浏览器打开 http://127.0.0.1:7341
```

开发：运行 `.\dev.ps1`（或双击 `dev.cmd`）。它用 cargo watch 跑 `auris-server`（改了 `crates/` 自动重新编译、重启），同时跑 Vite（前端热更新），并打开 http://localhost:5341；Ctrl+C 一起退出。缺 cargo-watch 或前端依赖时会先装好。桌面版 Auris 和它用同一个端口和数据库，要先退出。

想在桌面窗口里开发就用 `.\dev.ps1 -Desktop`：同样的后端和 Vite，但打开的是 Auris 桌面窗口（通过 `AURIS_DEV_URL` 指向 Vite），前端改动在窗口里即时生效，后端改动自动重启；关掉窗口即全部退出。只有改 `src-tauri/` 本身才需要重新运行。

也可以手动分两步：先跑 `cargo run -p auris-server`，再在 `web/` 里 `npm run dev`（`/api` 代理到 7341）。

## 发版

代码在 GitHub 上（[stonejing/auris](https://github.com/stonejing/auris)），构建和发布也只在那里跑；git.forgotway.com 上的是镜像，不构建。

`.github/workflows/build.yml`：推 master 和 PR 就跑测试、构建前端（`web/dist` 会嵌进 release 版的 auris-server），再用 `npx @tauri-apps/cli@2.12.4 build` 打 NSIS 安装包，留在那次运行的 Artifacts 里；推 `v*` 标签再把安装包和它的 `.sha256` 发到 GitHub Releases（没有就新建，标签带 `-` 算预发布；重跑会替换同名文件）。标签和三处版本号必须一致，否则直接失败。官网的下载按钮自动指向最新的发布，发版不用改官网。

1. 改版本号：`src-tauri/tauri.conf.json`、`Cargo.toml`（workspace）、`web/package.json`，提交
2. `git tag v<版本>`，再 `git push github master v<版本>`

`.github/workflows/cloud.yml`：master 上云端、网页或官网有改动时，部署 Auris Cloud 到 oracle-test，把官网和网页版发布到 Cloudflare Pages。要用到的 Secrets 见 [docs/sync-design.md](docs/sync-design.md) 第 12 节；没设置时只构建和测试，并给出警告。

## 配置

这些都可以在应用里的「设置」页（侧边栏底部）修改和测试连接；它们保存在 `%APPDATA%\auris\config.json`（不在仓库里，不会被提交）：

```json
{
  "gemini": { "key": "<Gemini API key>", "model": "gemini-3.1-flash-lite" },
  "lark": { "url": "http://127.0.0.1:9233", "voice": "default", "engine": "", "style": "请用平稳、自然、娓娓道来的有声书朗读语气来念" },
  "library": "D:\\path\\to\\Calibre 书库"
}
```

所有字段都可省略。`gemini` 用于划词翻译（结果缓存在数据库里，同一段只调用一次）；`lark` 是语音服务的地址和精品朗读的声音、模型（`engine`，空为 Lark 默认）、语气（旧版本写的 `cosyvoice` 也认）。环境变量优先于文件：

| 变量 | 默认 |
|---|---|
| `AURIS_LIBRARY` | Calibre 当前使用的书库（读 `%APPDATA%\calibre\global.py.json`） |
| `AURIS_GEMINI_KEY` / `AURIS_GEMINI_MODEL` | 不设置则没有翻译 |
| `AURIS_LARK_URL` | `http://127.0.0.1:9233` |
| `AURIS_BIND` / `AURIS_PORT` | `127.0.0.1` / `7341`；设为 `0.0.0.0` 可让手机在局域网访问 |

数据位置：`%APPDATA%\auris\auris.db`（导入的文本、进度、设置），`%LOCALAPPDATA%\auris\`（音频缓存、转换后的 EPUB）。Calibre 的 `metadata.db` 只读打开，从不写入。

## 结构

- `crates/core`：Calibre 读取、EPUB 解析、文本清洗、Edge TTS 客户端、调用 Lark 的精品朗读客户端和音频缓存、SQLite 存储
- `crates/server`：axum HTTP API（`/api/...`）+ 内嵌的 Web 界面；`sync.rs` 和 Auris Cloud 同步，`narration.rs` 把精品朗读传上去
- `crates/cloud`：Auris Cloud，部署在 oracle-test 上的同步服务和网页版（PostgreSQL），设计和上线步骤见 [docs/sync-design.md](docs/sync-design.md)
- `crates/proto`：桌面版、云端和其他客户端之间的同步协议类型
- `ios`：iOS App（SwiftUI），听云端书架上的书，锁屏连续朗读，进度同步；构建见 [ios/README.md](ios/README.md)
- `src-tauri`：桌面外壳
- `web`：React 播放器

## 测试

```bash
cargo test -p auris-core
cargo run --release -p auris-core --example dump -- "<书库路径>" [book_id]   # 检查真实书籍的解析效果
```

快捷键：空格 播放/暂停，←/→ 上一句/下一句，PageUp/PageDown 上一章/下一章。

## 许可证

[GPL-3.0](LICENSE)
