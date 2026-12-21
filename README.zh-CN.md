<p align="center">
  <img src="site/public/favicon.svg" alt="Auris Logo" width="76" height="76" />
</p>

<h1 align="center">Auris</h1>

<p align="center">
  <strong>把你的私人书库，变成播客级有声书与沉浸式语言学习阅读器。</strong><br/>
  EPUB 智能文本清洗 · 逐词高亮听书 · 开放 TTS API · 生词记忆闭环（Happy Path / Anki）· 多端同步
</p>

<p align="center">
  <a href="https://github.com/stonejing/auris/releases/latest"><img src="https://img.shields.io/github/v/release/stonejing/auris?style=flat-square&color=b4532a" alt="Latest Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-blue?style=flat-square" alt="License" /></a>
  <img src="https://img.shields.io/badge/stack-Rust%20%2B%20Tauri%20%2B%20React%20%2B%20SwiftUI-2b2520?style=flat-square" alt="Tech Stack" />
  <a href="https://auris.forgotway.com"><img src="https://img.shields.io/badge/website-auris.forgotway.com-8a7d6f?style=flat-square" alt="Website" /></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

<p align="center">
  <img src="docs/assets/library.png" alt="Auris 书库主界面" width="920" />
</p>

---

## 为什么做 Auris？

绝大多数电子书阅读器的朗读功能只是“顺手加的”——页眉页脚、脚注编号 `[1]`、URL 链接、乱断行都会直接念进耳朵里；而传统有声书 App 又无法边听边看原文、划词查生词、记笔记或与自己的知识库联动。

**Auris** 用 Rust 从底层重构了一套兼顾 **深度阅读**、**自然听书** 与 **外语词汇记忆** 的开源工作流：

- **零门槛开箱即用**：直接**拖入任意 `.epub` 电子书**或添加普通本地文件夹即可开听；同时也完整兼容 **Calibre 多书库**（严格只读，绝不修改 `metadata.db`）。
- **播音级文本清洗流水线**：自动剥离页眉页脚、重复广告行、脚注角标、装饰符号，智能规范中英日数字、缩写与断句，让机器朗读听起来像真人有声书。
- **开放且自由的 TTS 语音生态**：内置免费 **Edge 神经网络语音**（支持逐词高亮、中英日自动切换），原生支持 **任意 OpenAI 兼容 TTS API**（OpenAI、硅基流动、Kokoro-FastAPI、Fish Audio、GPT-SoVITS 等），也支持本地 GPU 克隆音色整本后台预生成（Lark）。
- **完整的阅读背词闭环**：深度联动 **Happy Path** 间隔重复平台（整章生词自动下划线、点击查词自动入复习队列、一键“我认识”与撤销）；同时内置**独立生词本 + 一键导出 Anki (`.tsv`) / CSV / Markdown**，不依赖外部服务也能开箱背词。
- **学术与知识管理联动**：支持只读加载 **Zotero** 论文 PDF 并自动双向写入 **Obsidian** Markdown 笔记，EPUB 读书笔记也可一键导出 Markdown。

---

## 核心功能一览

### 1. 逐句/逐词高亮听书，边听边记笔记
音频播放与正文逐词/逐句高亮精准同步；点击任意句子即可从该处起播，支持睡眠定时（15/30/60 分钟或播完本章）、每本书独立语速、每日听书打卡目标，以及一键导出 Obsidian 风格 Markdown 读书笔记。

<p align="center">
  <img src="docs/assets/player-en.png" alt="Auris 英文听读与笔记侧栏" width="880" />
</p>

### 2. 中英日沉浸式精读：自动日语假名注音 + 护眼多主题
提供 **暖纸浅色 / 羊皮纸 / 深色护眼 / 跟随系统** 四套主题，支持字号、行距与衬线/无衬线字体自定义。阅读日语书籍时自动通过内置词典为汉字标注 **假名注音（Furigana）**（优先保留原书自带注音）。

<p align="center">
  <img src="docs/assets/player-ja-dark.png" alt="Auris 深色护眼模式与日语注音" width="880" />
</p>

### 3. 单词记忆闭环：Happy Path 深度联动 + 内置生词本与 Anki 导出
让外文阅读中的每一个生词都不会白查：
- **深度联动 Happy Path**：在设置中填入 Happy Path 地址与插件密钥后，打开英文/日文书自动在“没学过 / 正在学”的词下画出浅色下划线；点词即看释义并连同原句送入间隔重复复习队列，一键标「我认识」自动按原形归并（如 `cities → city`）并支持撤销，断网也会自动暂存补发。
- **开箱即用的内置生词本**：即使尚未配置 Happy Path，也可以在划词/点词后一键将单词、音标、释义与原书例句收入内置生词本，随时一键导出 **Anki 卡片（`.tsv`）**、**CSV** 或 **Markdown**。

<p align="center">
  <img src="docs/assets/vocab.png" alt="Auris 内置生词本与 Anki 导出" width="880" />
</p>

### 4. 接入任意开放 TTS API + 多音字/人名读音纠正
在设置页即可一键套用 **OpenAI / 硅基流动 / Kokoro 本地 / Fish Audio** 等预设，接入任何兼容 `/v1/audio/speech` 的云端或本地语音服务（支持在线测试与试听，保存即生效）；同时内置**多音字/专有名词读音纠正字典**，彻底告别听书出戏。

<p align="center">
  <img src="docs/assets/settings-tts.png" alt="Auris 开放语音 API 与读音纠正设置" width="880" />
</p>

### 5. 多端接力：桌面端、网页版、局域网与原生 iOS
电脑上听到一半，出门用局域网浏览器或自托管的 **Auris Cloud** + **原生 SwiftUI iOS App** 锁屏接着听，进度、笔记、语速与预生成语音自动同步。

<p align="center">
  <img src="docs/assets/mobile-library.webp" alt="移动端书架" width="230" />
  &nbsp;&nbsp;&nbsp;
  <img src="docs/assets/mobile-player.webp" alt="移动端播放器" width="230" />
</p>

---

## 1 分钟快速上手

### 方式一：直接下载桌面安装包（Windows）
1. 前往 [GitHub Releases](https://github.com/stonejing/auris/releases/latest) 下载 `Auris_<版本>_x64-setup.exe` 双击安装。
2. 直接把任意 `.epub` 电子书**拖进窗口**（或点击右上角 **`+ 导入 EPUB`**），也可以在 **设置 → 书库** 添加现有的 Calibre 书库或普通 EPUB 文件夹。
3. 打开任意一本书，按 **`空格键`**——内置免费 Edge 神经网络语音零配置直接开听！

### 方式二：从源码运行（Windows / macOS / Linux）
需要安装 [Rust](https://rustup.rs/)（stable）和 [Node.js](https://nodejs.org/) 20+：

```bash
# 1. 构建前端界面
cd web && npm install && npm run build && cd ..

# 2. 启动 Tauri 桌面应用（内置本地服务 + 原生窗口）
cargo run -p auris-desktop

# 或仅启动本地服务，在任意浏览器打开 http://127.0.0.1:7341
cargo run -p auris-server
```

---

## 开放语音 API 与 AI 翻译配置指南

所有服务均可在应用内 **设置页** 图形化配置并实时测试连接，也支持通过 `%APPDATA%\auris\config.json`（Linux：`~/.config/auris/config.json`，macOS：`~/Library/Application Support/auris/config.json`）或环境变量配置。

### 支持的 TTS 语音引擎

| 语音服务 | 特点 | 示例 Base URL | 示例模型 |
|---|---|---|---|
| **Edge 语音** *(内置默认)* | 免费免配置、支持逐词高亮、中英日自动切换 | 内置直连 | Neural Voices |
| **OpenAI TTS** | 多语言自然度极高、支持语气指令 | `https://api.openai.com/v1` | `gpt-4o-mini-tts` / `tts-1` |
| **硅基流动 SiliconFlow** | 国内直连、高性价比云端 CosyVoice2 | `https://api.siliconflow.cn/v1` | `FunAudioLLM/CosyVoice2-0.5B` |
| **Kokoro-FastAPI** | 100% 本地离线、低显存/CPU 可跑、零费用 | `http://127.0.0.1:8880/v1` | `kokoro` |
| **Fish Audio / GPT-SoVITS** | 兼容 OpenAI `/v1/audio/speech` 的任意服务 | 自定义地址 | 自定义模型 |
| **Lark** *(可选)* | 本地显卡克隆音色，后台整本预生成（CosyVoice / Qwen3-TTS / MOSS-Nano） | `http://127.0.0.1:9233` | 本地 GPU |

### `config.json` 配置示例

```json
{
  "libraries": [
    { "id": "books", "name": "我的电子书", "path": "D:\\Books\\EPUB" }
  ],
  "openai_tts": {
    "url": "https://api.openai.com/v1",
    "key": "sk-...",
    "model": "gpt-4o-mini-tts",
    "voices": ["alloy", "nova", "shimmer"],
    "instructions": "请用平稳、自然、娓娓道来的有声书语气朗读"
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

> **提示**：划词翻译同时支持 **Google Gemini**（`"gemini": { "key": "...", "model": "gemini-3.1-flash-lite" }`）以及本地 **Ollama**（`http://127.0.0.1:11434/v1`，API Key 留空即可）。

<details>
<summary><strong>环境变量一览</strong></summary>

| 环境变量 | 说明 |
|---|---|
| `AURIS_LIBRARY` | 指定书库路径（支持 Calibre 书库或普通 EPUB 文件夹） |
| `AURIS_BIND` / `AURIS_PORT` | 监听地址与端口（默认 `127.0.0.1` / `7341`；设为 `0.0.0.0` 可局域网手机访问） |
| `AURIS_TTS_URL` / `AURIS_TTS_KEY` / `AURIS_TTS_MODEL` / `AURIS_TTS_VOICES` | 开放语音 API（OpenAI 兼容） |
| `AURIS_LLM_URL` / `AURIS_LLM_KEY` / `AURIS_LLM_MODEL` | OpenAI 兼容划词翻译 API |
| `AURIS_GEMINI_KEY` / `AURIS_GEMINI_MODEL` | Gemini 划词翻译 API |
| `AURIS_HAPPYPATH_URL` / `AURIS_HAPPYPATH_KEY` | Happy Path 生词本联动 |
| `AURIS_LARK_URL` | 本地 Lark 语音服务地址（默认 `http://127.0.0.1:9233`） |
| `AURIS_DATA_DIR` / `AURIS_CACHE_DIR` | 自定义数据库/配置目录与音频缓存目录 |

</details>

---

## 同类开源项目对比（帮你做选型）

| 维度 | **Auris** | Calibre-Web | Audiobookshelf | Koodo Reader |
|---|---|---|---|---|
| **核心定位** | EPUB 智能听书 + 外语精读记忆 | Calibre 网页书架 | 已有音频/播客管理 | 全能格式电子书阅读器 |
| **中英日播音级文本清洗** | 内置 Rust 多阶段流水线 | 无 | 无 | 基础 |
| **逐词高亮同步听书** | 原生支持 | 无 | 无 | 有限 |
| **开放 TTS API / 本地克隆** | Edge + OpenAI 兼容 API + Lark | 无 | 无 | 基础 |
| **背词闭环（Happy Path / Anki）** | 原生联动 + Anki 导出 | 无 | 无 | 无 |
| **日语自动假名注音** | 内置离线词典标注 | 无 | 无 | 无 |
| **Zotero 论文 + Obsidian 笔记** | 原生支持 | 无 | 无 | 无 |
| **最适合谁** | 想把书库变成有声书并兼顾语言学习/知识沉淀 | 仅需网页浏览和分享 Calibre 书库 | 已有大量 MP3/M4B 有声书文件 | 需要阅读 PDF/DJVU/FB2 等多种格式 |

---

## Docker 一键自托管 Auris Cloud

想在自己的 NAS 或 VPS 上搭起多端同步云书架？3 分钟即可部署：

```bash
# 1. 一键启动 PostgreSQL + Auris Cloud
POSTGRES_PASSWORD=your_strong_password docker compose up -d

# 2. 创建第一个管理员账号
echo "your_admin_password" | docker compose exec -T auris-cloud auris-cloud add-user admin --admin
```

部署完成后访问 `http://localhost:18097`，或在桌面版 **设置 → 云同步** 登录即可。生产环境 HTTPS 与 Nginx 配置详见 [docs/sync-design.md](docs/sync-design.md)。

---

## 架构与可复用模块（致开发者）

```mermaid
flowchart LR
    Sources["EPUB 文件 / 文件夹 / Calibre (只读) / Zotero (只读)"] --> Core["auris-core (Rust)\nEPUB 解析 · 文本清洗 · 日语注音 · SQLite"]
    Core --> Server["auris-server (axum HTTP API)"]
    Core --> TTS["多引擎 TTS 层\nEdge · OpenAI 兼容 API · Lark GPU"]
    Server --> Desktop["Tauri 桌面端 + React 界面"]
    Server --> HP["Happy Path / 内置生词本 & Anki"]
    Server --> Obsidian["Obsidian Markdown 导出"]
    Server <--> Cloud["auris-cloud (PostgreSQL 云同步)"]
    Cloud <--> iOS["原生 SwiftUI iOS App"]
```

如果你也在开发阅读器、AI 播客或 TTS 应用，欢迎直接参考或复用 [`crates/core/src/`](crates/core/src/) 中的独立模块：
- [`clean.rs`](crates/core/src/clean.rs)：中英日 EPUB 文本清洗、页眉页脚去重、数字/缩写规范化与自然断句。
- [`tts.rs`](crates/core/src/tts.rs)：内容寻址音频缓存、并发请求合并、OpenAI 兼容 TTS 客户端与 UTF-16 词级时间戳对齐（`align_words`）。
- [`furigana.rs`](crates/core/src/furigana.rs)：基于嵌入式 IPADIC（`lindera`）的离线日语汉字假名注音与分词。
- [`happypath.rs`](crates/core/src/happypath.rs)：英文屈折词形还原、停用词过滤与断网容错生词同步客户端。

用内置 CLI 工具直接检查任意真实 EPUB 的清洗效果：
```bash
cargo run --release -p auris-core --example dump -- "<书库路径>" [book_id]
```

---

## 快捷键

| 快捷键 | 功能 |
|---|---|
| `空格` | 播放 / 暂停 |
| `←` / `→` | 上一句 / 下一句 |
| `PageUp` / `PageDown` | 上一章 / 下一章 |
| `Esc` | 关闭菜单与翻译卡片 |

---

## 路线图（Roadmap）

- [x] 支持拖入本地 EPUB 与普通文件夹书库（解除 Calibre 强绑定）
- [x] 支持任意 OpenAI 兼容 TTS API（OpenAI / 硅基流动 / Kokoro / Fish Audio 等）
- [x] 支持 OpenAI 兼容翻译引擎（DeepSeek / OpenAI / Ollama）与 Gemini 切换
- [x] 阅读多主题（浅色/羊皮纸/深色）、字号行距排版与多音字读音纠正
- [x] 内置生词本 + 一键导出 Anki / CSV / Markdown + EPUB 笔记导出 Markdown
- [x] 提供 `docker-compose.yml` 一键自托管 Auris Cloud
- [ ] 将 Happy Path 查词与生词下划线能力同步到网页版与 iOS 端
- [ ] 支持将预生成音频一键导出为带章节的 `.m4b` 有声书
- [ ] 书库级全文搜索（`FTS5`）与 Happy Path 反向回跳原句播放
- [ ] GitHub Actions 自动打包 macOS 与 Linux 桌面安装包

---

## 参与贡献与许可证

欢迎提交 Issue、分享奇葩 EPUB 清洗样本或发起 Pull Request，详情请阅读 [CONTRIBUTING.md](CONTRIBUTING.md)。

本项目采用 **[GPL-3.0](LICENSE)** 开源许可证。
