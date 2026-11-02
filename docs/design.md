# Auris — 个人听书系统设计

> 状态：设计稿 v0.1（2026-10-31），待确认后开始实现。

## 1. 目标与范围

- **听书为主**：从 Calibre 书库选书 → 清洗文本 → 智能 TTS → 带句子高亮的播放器。
- **中文为主，少量英文**，中英混排要能正确朗读。
- **只处理 EPUB**。MOBI/AZW3/PDF 不读，也不自动转换：需要的话由用户自己在 Calibre 里转成 EPUB。
- **能与 retroword（语言学习平台）和 Claude 会话联动**：划词翻译 → 加入生词本；从生词卡回到书中原句播放。

现状调查（2026-10-31）：

| 项 | 数据 |
|---|---|
| 书库 | `D:\OneDrive\ApplicationData\Calibre 书库`，589 本 |
| 语言 | 中文 233 · 英文 70 · 日文 22（其余未标注） |
| 格式 | EPUB 221 · MOBI 220 · AZW3 23 · PDF 368；可转 EPUB 的共 320 本 |
| Calibre | 安装在 `D:\Programs\Calibre2`（带 `calibredb` / `ebook-convert`） |
| retroword | Go + Gin REST API，`/api/v1/vocab/decks/:id/cards[/batch]`，JWT 认证 |

## 2. 技术选型：Rust 核心 + Tauri 外壳 + Web 前端

| | Rust 核心 + Tauri | Electron | 纯 Rust GUI |
|---|---|---|---|
| 体积 / 内存 | ~10 MB / 低 | ~150 MB / 高 | 小 |
| 文本处理、并发预生成音频 | 强 | 一般（Node） | 强 |
| UI 开发效率 | Web（React），高 | Web，高 | 低 |
| 手机通过浏览器听 | 同一套 Web UI 直接复用 | 需另起服务 | 不行 |
| 你已有的经验 | laneup-agent 就是 Tauri | lol-coach | — |

**结论：用 Tauri。** 关键设计是**把核心做成一个本地 HTTP 服务（axum）**：Tauri 窗口、手机浏览器、MCP、retroword 都调用同一套 API。Tauri 只是一个在进程内启动服务、再打开窗口的外壳。这样“用 MCP 还是 API”就不用二选一了，见第 6 节。

```
┌──────────────── auris (Rust, 单一可执行文件) ─────────────────┐
│ calibre  (只读 metadata.db)    epub (解析/章节/段落)            │
│ clean    (文本清洗流水线)       tts  (TtsProvider trait)        │
│ store    (自己的 SQLite)        api  (axum: REST + WebSocket)  │
│ mcp      (stdio MCP 服务, 复用同一套 core)                      │
└───────────────────────────────────────────────────────────────┘
     ▲ Tauri 窗口       ▲ 手机浏览器(局域网)    ▲ retroword       ▲ Claude
     │ (Web UI)          │ (同一 Web UI)          │ (REST)          │ (MCP)
```

运行形态：

- `auris`：Tauri 桌面应用（启动内置服务 + 窗口 + 托盘）
- `auris serve`：无界面服务模式
- `auris mcp`：stdio MCP 服务，供 Claude Code / Claude Desktop 配置使用

Cargo workspace：`crates/core`（calibre/epub/clean/tts/store）、`crates/server`（axum）、`crates/mcp`（rmcp）、`src-tauri`、`web/`（React + Vite + TS）。

## 3. 数据

### 3.1 Calibre（只读）

- 以 `?mode=ro` 只读打开 `metadata.db`，**永不写入**。Calibre 开着也不冲突，OneDrive 同步也不受影响。
- 读取 `books / authors / tags / series / languages / data / comments`，封面取 `cover.jpg`。
- 用 `library_id.uuid` + `books.id` 标识一本书；书库增删后重新扫描。

### 3.2 Auris 自己的库

放在 `%APPDATA%\auris\auris.db`，**不放在 OneDrive 里**，避免同步冲突。

| 表 | 作用 |
|---|---|
| `imports` | 已导入的书：epub 路径、文件哈希、清洗器版本 |
| `segments` | 清洗后的句子：`book, chapter, para, sent, text_raw, text_tts, lang` |
| `segments_fts` | FTS5 全文检索，给 retroword 和 Claude 查书中原句用 |
| `progress` | 每本书的当前位置、语速、声音 |
| `bookmarks` / `highlights` | 书签、划线、批注 |
| `lookups` | 划词记录：原词、句子上下文、翻译、是否已推送 retroword |
| `overrides` | 用户手动修正的读音或替换规则（全局或单本书） |

**定位符（Locator）** 是联动的基础：`auris://book/<lib>/<id>/c<chapter>/p<para>/s<sent>`。retroword 的生词卡、Claude 的回答、书签都用它指回书里的原句。

### 3.3 音频缓存

`%LOCALAPPDATA%\auris\audio\<hash(text_tts+voice+rate)>.mp3`，按 LRU 控制容量。播放时预生成后面 N 句。

## 4. 文本清洗流水线（核心难点）

每一步都是独立的 pass，可单测、可按书关闭：

1. **结构抽取**：只取正文 block（`p, h1-6, li, blockquote`），丢掉 `nav`、隐藏元素、脚注区、`<sup>` 注释号、图片 alt 中的文件名。
2. **噪声清除**：URL、邮箱、`[1]` `①` `*` `†` 等注释标记、页码、装饰线（`———` `※※※` `★`）、emoji、残留 Markdown 或 HTML 实体、全半角混乱的空白。
3. **页眉页脚、重复行检测**：同一行在多章重复出现就删掉（对转换来的 MOBI 尤其有用）。
4. **断行修复**：中文段内的硬换行直接拼接；英文行尾的连字符 `-\n` 合并成一个词。
5. **规范化（Normalization）**
   - 中文：年份 `1998年`→一九九八年、`3.5%`→百分之三点五、`第3章`、`10:30`、`¥20`、`km/kg` 等单位、`~`、`—`；书名号、引号内容保持停顿。
   - 英文：`Mr. / Dr. / e.g. / U.S.` 不能当成句尾，`1990s`、`$20`、序数词、罗马数字章节号。
6. **断句**：中文按 `。！？；…` 加引号闭合规则，英文按标点加缩写表；过长的句子在逗号处二次切分（每段不超过约 150 字）。
7. **语言分段**：按 Unicode 脚本把句子切成中文片段和拉丁片段，标注 `lang`。用多语言声音时整句交给它读；否则按片段分别选中文和英文声音，再无缝拼接。
8. **疑难段落（可选）**：表格、公式、代码、诗歌排版等规则判为“不可读”的段落，交给 Claude 改写成口语化文本，结果按 hash 缓存，只花一次钱。默认关闭。
9. **用户覆盖**：`overrides` 表里的读音和替换规则最后执行，比如多音字、人名。

`text_raw` 用来显示和高亮，`text_tts` 用来朗读，两者都保留。

## 5. TTS

声音 id 格式为 `<provider>:<name>`。每句话按检测到的语言选用对应语言的声音；语速由播放器调节（`playbackRate`），所以改语速不需要重新合成。

Edge 语音由 Auris 直接合成；精品朗读交给本机共享的语音服务 [Lark](../../lark)（`D:\Code\project\lark`，默认 `http://127.0.0.1:9233`，可在设置页或 `AURIS_LARK_URL` 改）。结果都存进本地音频缓存：

| Provider | 用途 |
|---|---|
| **Edge**（默认，`edge:`） | 快速语音，边听边生成：Auris 用 `msedge-tts` 直连 Edge 的朗读服务，要联网，不经过 Lark。返回 MP3 和每个词的起止时间（WordBoundary），用来高亮正在念的词。可选音色来自 Edge 的声音列表（中、英、日），连不上时只列内置的几个 |
| **Lark**（`lark:<engine>/<voice>`） | 快速语音的另一种选择：Lark 的 `POST /tts`，用指定的模型和声音现场合成，和精品朗读共用显卡排队。返回 WAV，没有逐词时间，只高亮整句。声音列表里列出 Lark 每个模型和每个声音的组合（中、英、日都列），Lark 没在运行时不列 |
| **精品朗读**（`cosy:`） | Lark 的 `POST /tts`，用设置里选的模型（`engine`：`cosyvoice`、`qwen-tts`、`moss-nano`，空为 Lark 默认），在显卡上排队，比实时慢，所以在后台按整本书预先生成，播放时有就用。返回 WAV |

Lark 没启动时，Edge 语音不受影响；精品朗读的试听会报“连不上 Lark 语音服务……请先启动 Lark”，后台预生成暂停并每 30 秒重试。

## 6. 联动设计：API 是底座，MCP 是 API 的一个面

两种对接方式解决的是不同的问题：

- **REST API**：给**程序**用，也就是 retroword 和 Web UI。确定、快，可以写进业务逻辑。
- **MCP**：给 **Claude** 用。在任意 Claude 会话（包括 retroword 的开发会话、学习会话）里，Claude 可以查你的书、取原句、看你正在听什么、帮你加生词。

两者共享 `core`，MCP 工具只是 API 的薄封装，所以不会出现两套逻辑。

### 6.1 REST API（`http://127.0.0.1:7341/api`）

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/books?q=&lang=&tag=` | 书目（来自 Calibre） |
| GET | `/books/{id}` · `/books/{id}/toc` | 详情、目录 |
| POST | `/books/{id}/import` | 解析并清洗（异步，通过 WS 推送进度） |
| GET | `/books/{id}/chapters/{n}` | 本章的句子列表（含 raw、tts、lang、locator） |
| GET | `/tts?seg={locator}&voice=&rate=` | 音频（带缓存）和词边界 |
| GET/PUT | `/progress/{id}` | 阅读进度 |
| GET | `/passages?locator=&context=2` | 某句及其前后文，**retroword 回跳用** |
| GET | `/search?q=&book=` | 全文检索，**找生词出现在哪些书里** |
| POST | `/lookups` | 划词：`{text, locator}` → 翻译 + 词典结果 |
| POST | `/lookups/{id}/push` | 推送到 retroword 的生词卡组 |
| GET | `/now` | 当前播放的书和句子 |
| WS | `/events` | 播放、导入、划词等事件流 |

默认只监听 `127.0.0.1`。开启“局域网访问”后，手机访问需要配对 token。

### 6.2 MCP 工具（`auris mcp`）

`list_books` · `search_text` · `get_passage` · `now_playing` · `recent_lookups` · `add_vocab` · `play_at`

示例：在 Claude 会话里说“把我昨天听书时划的英文生词做成卡片”，Claude 依次调用 `recent_lookups` → `add_vocab`。

### 6.3 与 retroword 的对接

**方向 A：Auris → retroword（划词翻译加生词）**

1. 在播放器里选中一个词或句子，弹出翻译和释义（词典 + 可选的 LLM）。
2. 点击“加入生词本”，调用 retroword 的 `POST /api/v1/vocab/decks/{deck}/cards`，正面是词，背面是释义，**例句是书中原句并附 locator**。

**方向 B：retroword → Auris（从卡片回到书里）**

复习卡片时点“在书中听”，按 locator 调用 `GET /passages` 和 `/tts`，播放原句及前后文，作为语境听力。这也可以直接喂给 retroword 的 shadowing（跟读）功能，当作 `scriptText`。

**retroword 需要的小改动**（在 retroword 项目里做）：

- Card 增加可选字段 `source_ref`（locator）和 `source_sentence`。
- 增加一个本机 API Key 认证方式（或者由 Auris 保存一个账号来换 JWT），供 Auris 调用。

## 6.4 读论文：Zotero 里的 PDF

论文不听，只看。Auris 在这里只管语言学习这一层：自动标出生词、查词、整句翻译、笔记，笔记写进 Obsidian。

**来源：Zotero（只读）。** 论文由 Zotero 集中管理。Zotero 运行时独占锁住 `zotero.sqlite`，所以 Auris 把它复制一份到缓存目录（`%LOCALAPPDATA%\auris\zotero.sqlite`，源文件变了才重新复制），从副本里读 PDF 附件和它所属条目的标题、作者、日期、分类。PDF 本身从 Zotero 的 `storage\<附件 key>\` 读，链接文件按绝对路径读。论文用 Zotero 附件的 key（8 位）命名。数据目录取 Zotero 设置里的 `dataDir`，没有就用 `%USERPROFILE%\Zotero`；`config.json` 的 `zotero` 可以改。

**阅读。** 前端用 pdf.js 原样渲染（双栏、公式、图表都保留），每页上面叠一层透明的文字层，用来点词、选句。页面按需渲染，记住读到第几页。

**生词：完全复用 Happy Path。** 和 EPUB 章节一样走 `english_terms → base_forms → lexicon/status → mark_for`，区别只是文字来自前端从 PDF 里抽出的全文（一次发整篇，服务端分批，缓存 10 分钟）。标记用 CSS Custom Highlight API 画在文字层上，不改动 DOM。查词、“我认识”也走 Happy Path，来源写成 `zotero:<附件 key>/p<页>`，例句是前端从页面文字里截出的那一句。查到的词同时记一份在本地 `paper_words`，用来写进 Obsidian。

**翻译。** 复用 `/translate`（Gemini，按上下文，结果缓存）。PDF 里行末的连字符断词（`trans-` + `lation`）在抽文字时拼回去。

**笔记 → Obsidian。** 笔记存在 `paper_notes(paper, page, quote, note)`。每次增删改笔记或查词后，Auris 把这篇论文写成 Obsidian 库里的一个 Markdown 文件（`config.json` 的 `obsidian`，例如 `D:\OneDrive\ApplicationData\Obsidian\80_research`），文件名是论文标题：

- 新文件带 frontmatter（标题、作者、年份、Zotero 链接、标签）；
- Auris 只改 `<!-- auris:begin -->` 和 `<!-- auris:end -->` 之间的部分（划线与笔记、生词表），文件里其他内容是用户自己的，不动；
- 每条笔记附 `zotero://open-pdf/library/items/<key>?page=N`，点开回到 Zotero 里的那一页。

| 方法 | 路径 | 用途 |
|---|---|---|
| GET | `/papers` | Zotero 里的论文 PDF 及读到的页 |
| GET | `/papers/{key}/pdf` | PDF 文件 |
| PUT | `/papers/{key}/progress` | 读到第几页 |
| GET/POST | `/papers/{key}/notes`，PATCH/DELETE `/paper-notes/{id}` | 笔记 |
| POST | `/papers/{key}/marks` | 整篇的生词标记（Happy Path） |
| POST | `/papers/{key}/lookup`、`/papers/{key}/known` | 查词、我认识（Happy Path） |
| GET | `/papers/{key}/words` | 这篇查过的词 |
| POST | `/papers/{key}/export` | 立即写入 Obsidian，返回文件路径 |

## 7. 分阶段

| 阶段 | 内容 |
|---|---|
| **M1 能听** ✅ | Calibre 书目浏览 → EPUB 导入（MOBI/AZW3 自动转换）→ 清洗 1–7（含重复行检测）→ TTS → 播放器（句子高亮、点句播放、语速、进度记忆、预生成、媒体键） |
| **M2 好听** | 逐词高亮、重复行检测、读音覆盖编辑器、MOBI/AZW3 自动转换、托盘与媒体键、局域网手机访问 |
| **M3 联动** | 划词翻译、推送 retroword、`/passages` 回跳、全文检索、MCP 服务 |
| **M4 增强** | LLM 疑难段落改写、导出 MP3 有声书（带章节） |

## 8. 待确认

1. 项目名 `auris`（拉丁语“耳朵”）可以吗？
2. 联动的说法“画册翻译”我理解为**划词翻译**（选中单词或句子即翻译），对吗？
3. 划词翻译的引擎：只用免费词典（英汉用 ECDICT 离线），还是允许调用 Claude API 做句子翻译？
4. 手机听书是否在 M1 就需要？
