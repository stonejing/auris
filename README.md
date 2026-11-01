# Auris

个人听书系统：读取 Calibre 书库，把 EPUB 清洗成适合朗读的句子，用 TTS 逐句朗读，并高亮当前句。设计见 [docs/design.md](docs/design.md)。

## 朗读依赖 Lark

Auris 自己不带语音引擎。所有声音都由本机共享的语音服务 [Lark](../lark)（`D:\Code\project\lark`）提供，默认地址 `http://127.0.0.1:9233`：

- 快速语音：Edge 在线音色（Lark 的 `POST /edge`，要联网），边听边生成，带逐词时间戳用来高亮；音色列表来自 Lark 的 `GET /edge/voices`；
- 精品朗读：CosyVoice（Lark 的 `POST /tts`，在显卡上排队），在后台为整本书预先生成。声音名是 Lark `voices\` 文件夹里的名字（`GET /voices`）。

Lark 的安装、模型下载和开机自启见它自己的 README；平时它由任务计划程序里的 `Lark` 任务在后台运行，没在跑时手动运行 `D:\Code\project\lark\start.ps1`。Lark 没启动时，播放和试听会提示“连不上 Lark 语音服务”，后台预生成会暂停，等它启动后自动继续。设置页「语音服务」里可以改地址、精品朗读的声音和语气，并测试连接。

## 运行

```bash
cd web && npm install && npm run build   # 构建界面（改了前端才需要）
cargo run -p auris-desktop               # 桌面应用（内置服务 + 窗口）
cargo run -p auris-server                # 或者只跑服务，浏览器打开 http://127.0.0.1:7341
```

开发：运行 `.\dev.ps1`（或双击 `dev.cmd`）。它用 cargo watch 跑 `auris-server`（改了 `crates/` 自动重新编译、重启），同时跑 Vite（前端热更新），并打开 http://localhost:5341；Ctrl+C 一起退出。缺 cargo-watch 或前端依赖时会先装好。桌面版 Auris 和它用同一个端口和数据库，要先退出。

想在桌面窗口里开发就用 `.\dev.ps1 -Desktop`：同样的后端和 Vite，但打开的是 Auris 桌面窗口（通过 `AURIS_DEV_URL` 指向 Vite），前端改动在窗口里即时生效，后端改动自动重启；关掉窗口即全部退出。只有改 `src-tauri/` 本身才需要重新运行。

也可以手动分两步：先跑 `cargo run -p auris-server`，再在 `web/` 里 `npm run dev`（`/api` 代理到 7341）。

## 配置

这些都可以在应用里的「设置」页（侧边栏底部）修改和测试连接；它们保存在 `%APPDATA%\auris\config.json`（不在仓库里，不会被提交）：

```json
{
  "gemini": { "key": "<Gemini API key>", "model": "gemini-3.1-flash-lite" },
  "lark": { "url": "http://127.0.0.1:9233", "voice": "default", "style": "请用平稳、自然、娓娓道来的有声书朗读语气来念" },
  "library": "D:\\path\\to\\Calibre 书库"
}
```

所有字段都可省略。`gemini` 用于划词翻译（结果缓存在数据库里，同一段只调用一次）；`lark` 是语音服务的地址和精品朗读的声音、语气（旧版本写的 `cosyvoice` 也认）。环境变量优先于文件：

| 变量 | 默认 |
|---|---|
| `AURIS_LIBRARY` | Calibre 当前使用的书库（读 `%APPDATA%\calibre\global.py.json`） |
| `AURIS_GEMINI_KEY` / `AURIS_GEMINI_MODEL` | 不设置则没有翻译 |
| `AURIS_LARK_URL` | `http://127.0.0.1:9233` |
| `AURIS_CALIBRE_DIR` | 自动查找 `ebook-convert`，用于 MOBI/AZW3 |
| `AURIS_BIND` / `AURIS_PORT` | `127.0.0.1` / `7341`；设为 `0.0.0.0` 可让手机在局域网访问 |

数据位置：`%APPDATA%\auris\auris.db`（导入的文本、进度、设置），`%LOCALAPPDATA%\auris\`（音频缓存、转换后的 EPUB）。Calibre 的 `metadata.db` 只读打开，从不写入。

## 结构

- `crates/core`：Calibre 读取、EPUB 解析、文本清洗、调用 Lark 的 TTS 客户端和音频缓存、SQLite 存储
- `crates/server`：axum HTTP API（`/api/...`）+ 内嵌的 Web 界面
- `src-tauri`：桌面外壳
- `web`：React 播放器

## 测试

```bash
cargo test -p auris-core
cargo run --release -p auris-core --example dump -- "<书库路径>" [book_id]   # 检查真实书籍的解析效果
```

快捷键：空格 播放/暂停，←/→ 上一句/下一句，PageUp/PageDown 上一章/下一章。
