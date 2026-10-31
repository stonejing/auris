# Auris

个人听书系统：读取 Calibre 书库，把 EPUB 清洗成适合朗读的句子，用 TTS 逐句朗读，并高亮当前句。设计见 [docs/design.md](docs/design.md)。

## 运行

```bash
cd web && npm install && npm run build   # 构建界面（改了前端才需要）
cargo run -p auris-desktop               # 桌面应用（内置服务 + 窗口）
cargo run -p auris-server                # 或者只跑服务，浏览器打开 http://127.0.0.1:7341
```

前端开发：先跑 `cargo run -p auris-server`，再在 `web/` 里 `npm run dev`（http://localhost:5341，`/api` 代理到 7341）。

## 配置

这些都可以在应用里的「设置」页（侧边栏底部）修改和测试连接；它们保存在 `%APPDATA%\auris\config.json`（不在仓库里，不会被提交）：

```json
{
  "gemini": { "key": "<Gemini API key>", "model": "gemini-3.1-flash-lite" },
  "azure": { "key": "<Azure Speech key>", "region": "eastasia" },
  "library": "D:\\path\\to\\Calibre 书库"
}
```

所有字段都可省略。`gemini` 用于划词翻译（结果缓存在数据库里，同一段只调用一次）；`azure` 启用神经语音。环境变量优先于文件：

| 变量 | 默认 |
|---|---|
| `AURIS_LIBRARY` | Calibre 当前使用的书库（读 `%APPDATA%\calibre\global.py.json`） |
| `AURIS_GEMINI_KEY` / `AURIS_GEMINI_MODEL` | 不设置则没有翻译 |
| `AURIS_AZURE_KEY` / `AURIS_AZURE_REGION` | 不设置则只用 Windows 内置语音 |
| `AURIS_CALIBRE_DIR` | 自动查找 `ebook-convert`，用于 MOBI/AZW3 |
| `AURIS_BIND` / `AURIS_PORT` | `127.0.0.1` / `7341`；设为 `0.0.0.0` 可让手机在局域网访问 |

数据位置：`%APPDATA%\auris\auris.db`（导入的文本、进度、设置），`%LOCALAPPDATA%\auris\`（音频缓存、转换后的 EPUB）。Calibre 的 `metadata.db` 只读打开，从不写入。

## 结构

- `crates/core`：Calibre 读取、EPUB 解析、文本清洗、TTS、SQLite 存储
- `crates/server`：axum HTTP API（`/api/...`）+ 内嵌的 Web 界面
- `src-tauri`：桌面外壳
- `web`：React 播放器

## 测试

```bash
cargo test -p auris-core
cargo run --release -p auris-core --example dump -- "<书库路径>" [book_id]   # 检查真实书籍的解析效果
```

快捷键：空格 播放/暂停，←/→ 上一句/下一句，PageUp/PageDown 上一章/下一章。
