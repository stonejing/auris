# Auris 多端与同步设计

> 状态（2026-11-03）：P0、P1 和 P3 第一版已完成。云端是多用户的（账号由管理员创建）；落地页和网页版已发布到 Cloudflare Pages，API 已部署在 oracle-test。对外可用还差两条 DNS 记录和 API 的证书，见第 12 节。iOS App 已在模拟器和 iPhone 16 上运行，离线下载和章节包还没做。

现在的 Auris 是一个桌面应用：`auris-server` 在本机读 Calibre、清洗 EPUB、调用 Edge 或 Lark 合成语音，进度存在本机的 `auris.db` 里。这份文档讨论的是把它扩展成多端：桌面版（Windows）、网页版（Cloudflare Pages）、iOS 原生 App，以后还可能有别的端。这些端要共享同一个书架、同一份进度和笔记，并且都能听到电脑上生成的精品朗读。

## 1. 各端的角色

```
   auris.forgotway.com (Cloudflare Pages)        auris-api.forgotway.com (oracle-test)
   ├─ /       落地页 (site/public)               nginx，只接受来自 Cloudflare 的请求
   └─ /app/   网页版 (web, build:cloud)  ──────►  ├─ /api/    auris-cloud (127.0.0.1:18097)
                                                   └─ /_media/ 封面和音频，由 nginx 直接发
                                                  auris-cloud ── PostgreSQL 14 (库 auris)
                                                       └─ Edge TTS / 以后的云端 TTS API
                        ▲ 推送书和音频, 同步          ▲ 同步               ▲ 同步
              ┌─────────┴──────┐             ┌────────┴────────┐  ┌─────────┴─────────┐
              │ 桌面版 Windows  │             │ 网页版（浏览器）│  │ iOS App (SwiftUI) │
              │ Calibre + Lark  │             │ 只能在线使用    │  │ 锁屏连续朗读      │
              └────────────────┘             └─────────────────┘  └───────────────────┘
```

| 端 | 负责什么 | 不负责什么 |
|---|---|---|
| **桌面版** | 唯一能读 Calibre 和解析 EPUB 的端，书的文本只能从这里来；唯一有 GPU、能跑 Lark 的端，精品朗读只在这里生成；把书和音频推到云端 | 不再是进度的唯一记录者 |
| **云端 auris-cloud** | 账号；保存每个用户所有端共享的状态（书架、文本、进度、笔记、设置）；存放音频；转发 Edge 和云端 TTS | 不解析 EPUB、不跑 Lark、不碰 Calibre |
| **网页版** | 在任何浏览器里在线听，复用现有的 React 前端 | 不能离线听；没有书库管理、论文、Lark 设置这些桌面功能 |
| **iOS** | 离线优先：把书和音频下载到手机上，锁屏、后台连续播放，联网时同步 | 不做书库管理 |

原则：

- **云端是共享状态的权威来源，但每个端在本地都有一份完整的副本**。桌面版和 iOS 离线时照常可用，联网后再同步。
- **只有一个端能写的数据，就让它单独写**：书的文本只由桌面版写，音频按内容寻址、写了就不再变。这类数据不会产生冲突，需要冲突处理的只剩进度、笔记和设置。

## 2. 云端存储：用 PostgreSQL

oracle-test 上已经在跑 PostgreSQL 14（happypath 在用，所有进程加起来约 23MB 内存），云端用它，新建一个库 `auris`、一个角色 `auris`，和 happypath 的数据互相隔离。

为什么用它而不用 SQLite：

- 多个端会同时推送和拉取（桌面版的后台同步、网页版、iOS），PostgreSQL 的并发写和事务更可靠。
- 增量同步需要一个全局递增的变更号（见第 4 节），用 `bigserial` 或 sequence 加事务就能直接得到。
- `LISTEN/NOTIFY` 可以直接用来做实时推送：在电脑上听，网页上的进度跟着动。
- 已经在跑，几乎不多占内存，以后备份也可以和 happypath 一起做。

注意：**数据库选型不能替代同步协议**。多端同步对不对，取决于第 4 节的规则，和用哪个数据库无关。各端本地依然用 SQLite：桌面版用现有的 `auris.db`，iOS 用 GRDB。

**目前 oracle-test 上没有任何备份**（crontab 和定时器里只有 certbot）。云端一旦成为进度和笔记的权威来源，就必须有备份：

- 每晚 `pg_dump` 两个库（auris 和 happypath），用 rsync 同步到 oracle-network（剩 136G），保留 14 天。
- 精品朗读音频的目录也用 rsync 同步到 oracle-network。Edge 的音频随时可以重新生成，不用备份。

## 3. 全局标识

### 3.1 书

现在的书号是 `(lib, Calibre id)`。`lib` 是本机给书库起的名字，Calibre id 只在一个书库里唯一，所以这两个都不能跨设备使用。

- **书的全局 id 用 Calibre 的 `books.uuid`**：每本书在 Calibre 里都有，换电脑、换书库路径也不会变。`calibre.rs` 现在还没读这一列，需要加上。本地的 `imports` 表加一列 `uid`。
- **文本版本 `rev`** = sha256(清洗器版本 `clean::VERSION` + 源文件大小和修改时间)，取前 16 个十六进制字符。同一个 `rev` 下句子的编号 `seq` 不会变。清洗器升级或换了 EPUB，就生成新的 `rev`。

### 3.2 进度和笔记的定位

进度记录为 `(uid, rev, seq, anchor)`，`anchor` 是那句话的原文。

如果一个端上的 `rev` 和云端不一样，就沿用 `Store::save_import` 现有的做法：在新版本里找原文相同、离原位置最近的那句。这套逻辑要从 `Store` 里抽出来，桌面版和云端共用，iOS 用 Swift 照着再写一份，只有十几行。

### 3.3 音频

现有的缓存 key 是 `sha256(voice|style|text)`，**这本身就是按内容寻址**：同一句话、同一个声音，不管在哪个端生成，key 都一样。云端直接用它做文件名，上传前先用 `POST /api/sync/clips/missing` 成批问云端缺哪些，已有就跳过，不会重复上传。

key 里有精品朗读的模型和语气，所以桌面版把这几项作为 `narrator` 设置（`auris_proto::Narrator`）告诉云端，云端用同一个函数 `auris_core::tts::clip_key` 自己算出每句的 key。这样不需要「句子 → 音频」的映射表，书出新 `rev`、句子挪了位置也还能找到音频。改 `clip_key` 的算法会让本地和云端的音频都失效。

## 4. 同步协议

### 4.1 数据按写入方式分三类

| 数据 | 谁写 | 冲突处理 |
|---|---|---|
| 书的元数据、章节、句子 | 只有桌面版 | 不会冲突：按 `rev` 整体替换 |
| 音频文件和逐词时间戳 | 桌面版（Lark）、云端（Edge 和云端 TTS） | 不会冲突：按内容寻址，写入后不再改 |
| 进度、笔记、每本书的语速、同步设置、书架状态（在读、读完、隐藏） | 所有端 | 见 4.3 |

### 4.2 拉取和推送

云端每张需要同步的表都有一列 `version bigint`，每次写入时从同一个全局 sequence 取号。笔记删除不真正删掉记录，只设置 `deleted`。所有写入在云端进程里排队，一次一个，所以版本号按顺序提交，拉取时不会漏掉还没提交完的版本。

- **拉取**：`GET /api/sync/changes?since=<cursor>` 返回 `version > cursor` 的所有变更，以及新的 cursor。分页取，每页 500 条。各端在本地保存自己的 cursor。
- **推送**：`POST /api/sync/push` 一次发一批改动，每条带上 `at`（这个改动在客户端发生的时间）。设备由 token 决定，不用客户端自己报。每条都是「当前状态 + 时间」，按 4.3 节比较时间后写入，同一条推两次结果一样，所以不需要另外的去重 id。
- **实时推送**：`GET /api/sync/events` 是一个 SSE 连接，有新变更时云端发一个 `changed` 事件，客户端收到后马上去拉一次。只有一个云端进程，用进程内的广播就够，不需要 `LISTEN/NOTIFY`。桌面版目前每 30 秒同步一轮，本机有改动后 5 秒内也会同步一轮；iOS 回到前台时拉一次，再加上后台刷新。
- 桌面版本地有一张 `sync_dirty` 表：本机改了进度、笔记、语速或设置，就记下「哪一项、什么时候改的」。推送时发这一项的当前状态，成功后清掉标记。同一项连续改很多次，只会推送一次最新的。从云端拉来的改动直接写入、不留标记，并且比本机还没推送的改动旧时不覆盖。

### 4.3 冲突规则

**进度**：以最近一次真正在听的那个端为准。

- 比较的是 `at`（客户端事件发生的时间），不是服务器收到的时间。手机离线听完一个小时再联网，它的进度依然算新的。
- 为了应对设备时钟不准，服务器拒绝 `at` 比服务器当前时间晚 5 分钟以上的写入，并用自己的时间替换。
- 每个端的最新位置都单独保存一份（`progress_by_device`）。打开一本书时，如果别的端的位置比本地的新，并且差了不止几句，就提示「在 iPhone 上听到第 12 章『……』，跳过去？」，不要悄悄跳过去。Kindle 的跨设备同步也是这么做的。
- 播放时进度最多每 10 秒推送一次；暂停、切章、App 退到后台时立刻推送。

**笔记**：每个字段（`note`、`seq`、`deleted_at`）按 `at` 分别比较，较新的覆盖较旧的。新建笔记用客户端生成的 UUID，两个端同时离线写笔记也不会冲突。

**设置**：分成两类。

- 同步的：每本书的语速、默认音色、精品朗读的开关。
- 只留在本机的：Lark 地址、书库路径、Gemini key、iOS 的下载策略。

同步的设置按 key 逐个比较时间。

### 4.4 云端书架里放哪些书

不是 Calibre 里的每一本书都要推到云端。推送的规则：

- 桌面版每本书上有「放到云端书架」的开关；
- 有过进度的书自动推送；
- 加入精品朗读预生成队列的书自动推送。

推送的内容是这本书的元数据、封面、章节和全部句子：`PUT /api/books/{uid}/revs/{rev}`，正文 gzip 后上传，一本书一般只有几 MB。

## 5. 音频

### 5.1 统一编码成 MP3

- Edge 本身输出 `audio-24khz-48kbitrate-mono-mp3`。
- **Lark 现在输出 WAV**，24kHz 单声道 16 位，每秒约 48KB，一本 10 小时的书大约 1.7GB，没法上传，也没法下载到手机上。
- 桌面版在上传前把 Lark 的 WAV 编码成同样规格的 MP3（24kHz、48kbps、单声道），用的是 `mp3lame-encoder` 这个 crate，它自带 LAME 源码，在 Windows 上也能编译。不管 Lark 的模型输出 24kHz 还是 48kHz，都转成这个规格。编码后一本 10 小时的书约 210MB。本机缓存里仍然是 WAV。
- 统一成同一种规格的好处：
  - MP3 文件可以**直接按字节首尾相接**，云端拼接章节包不需要 ffmpeg，在只有 1/8 核的 VPS 上也不费 CPU；
  - iOS 的 AVPlayer 原生就能播 MP3。

每句开头会有大约 50ms 的编码器延迟。对人声来说，句与句之间本来就有停顿，可以接受。

### 5.2 章节包

iOS 后台播放时，最稳的方式是一章一个连续的文件，而不是一句一个文件来回切换。

- `GET /api/books/{uid}/revs/{rev}/chapters/{idx}/pack?voice=<voice id>` 返回一个清单：每句的 `seq`、在整章里的开始和结束时间（毫秒）、逐词时间戳（如果有），以及这个包的音频地址 `/media/packs/<sha256>.mp3`。
- 只要这一章每句的音频都已经有了，云端就把它们拼接起来，保存成包。缺句子就返回 `missing: [...]`，如果是 Edge 音色，云端就在后台补合成。
- 网页版和桌面版继续一句一句地播（现有的 `engine.ts`），也可以选择改成按章节包播放。

### 5.3 存储和磁盘配额

oracle-test 还剩 34G。

| 目录 | 内容 | 能不能清理 |
|---|---|---|
| `/var/lib/auris/media/clips/premium/<owner>/` | 桌面版上传的 Lark 音频，由 `/api/narration/<key>.mp3` 发 | **不能自动清理**；每晚的 `pg-backup`（`deploy/pg-backup`）把它同步到 oracle-network 的 `~/backups/oracle-test/premium/`，只增不删 |
| `/var/lib/auris/media/clips/` | 云端合成的 Edge 音频 | 按最近使用时间清理，上限 8G（清理还没做） |
| `/var/lib/auris/media/packs/` | 章节包 | 随时可以重新拼接，上限 8G |

精品音频按用户分目录，和 Edge 音频也分开：云端没法验证上传的内容和文件名对得上，这样传错或故意传坏的音频只有上传者自己听得到。代价是两个用户朗读同一本书、用同一个声音时会各存一份。

磁盘剩余不到 5G 时，拒绝上传（507）并写错误日志。等到精品朗读真的多到放不下时，再考虑把冷门书的音频挪到 oracle-network。

音频文件由 nginx 直接发：auris-cloud 校验 token 之后，返回 `X-Accel-Redirect`，这样支持 Range 请求，发大文件也不占应用进程。地址里带 sha256，所以响应头设成 `Cache-Control: private, max-age=31536000, immutable`。

### 5.4 云端 TTS

- 把 `tts.rs` 里的 `edge_say` 和其他与 provider 无关的部分拆到 `auris-core` 的一个 feature 下面，让云端也能用。云端用信号量限制并发，最多同时 2 路。
- 继续使用现有的 `provider:name` 音色 id 格式。以后接其他云端 TTS API，只需要加新的 provider（例如 `azure:`、`minimax:`、`openai:`），API key 只放在云端的 `/etc/auris.env` 里。`GET /api/voices` 把所有可用的音色合并在一起返回。
- iOS **不直接连 Edge**，而是通过云端合成：不用在 Swift 里重新实现 Edge 的 WebSocket 协议和 `Sec-MS-GEC` 签名；Edge 改协议时只要改云端一处；合成出来的音频所有端共用。

### 5.5 远程预生成精品朗读

想在手机上让电脑预生成某本书的精品朗读：把现在本机的 `pregen` 队列表也同步到云端。桌面版在线时拉取队列，用 Lark 生成后上传，上传完后各端会看到这本书「精品朗读已就绪」。电脑不开机时，任务就一直排在队列里等。

## 6. 账号和鉴权

多个用户，每人多个设备。

- **账号**：用户名 + 密码（argon2 哈希），存在 `users` 表。没有公开注册：第一个账号在服务器上用 `echo 密码 | auris-cloud add-user 名字` 创建（第一个总是管理员），之后由管理员在网页版的「设置 → 用户管理」里新建、重置密码（同时让那人的其他设备退出）或删除（连同他的所有数据）。每人可以在「设置 → 账号」里改自己的密码。
- **数据按用户隔离**：书、句子、进度、笔记、语速、设置和设备都带 `owner` 列，所有查询都按它过滤；同一本书（同一个 Calibre uuid）在不同用户那里是两份。Edge 音频按内容寻址，所有人共用，不含个人信息；精品音频按用户分开（见 5.3）。
- **设备 token**：每个设备第一次用用户名和密码登录，`POST /api/auth/login` 返回一个随机 32 字节的 token，库里只存它的哈希，带设备名和最后使用时间。桌面版把 token 存在 `config.json` 的 `cloud` 一节，iOS 存在 Keychain 里，网页版用 `HttpOnly; Secure; SameSite=Lax` 的 cookie。设置页里能看到自己的所有设备，可以退出任意一个。
- **跨域**：网页版在 `auris.forgotway.com`，API 在 `auris-api.forgotway.com`。两者同属 forgotway.com，cookie 算同站，会随请求发送；API 只对 `AURIS_WEB_ORIGINS` 里的来源允许带凭据的跨域请求。
- nginx 和 retroword 一样，只接受来自 Cloudflare 的请求（`$from_cloudflare`），并设置 `client_max_body_size 100m`，和 Cloudflare 免费版单次请求 100MB 的上限一致。

## 7. 部署（oracle-test）

照着 happypath 现有的布局来：

```
/opt/auris/server          当前版本的二进制文件（x86_64-unknown-linux-gnu）
/opt/auris/server.prev     上一个版本，用于回滚
/etc/auris.env             DATABASE_URL、AURIS_WEB_ORIGINS
/var/lib/auris/media/      封面（按用户分目录）和音频
/etc/nginx/sites-available/auris   auris-api.forgotway.com，Let's Encrypt（证书签好后再启用）
```

systemd 单元 `auris.service`：`User=ubuntu`、`127.0.0.1:18097`（18090 已被 burrow 占用）、`MemoryMax=200M`、`Requires=postgresql.service`、`Restart=on-failure`。

落地页和网页版在 Cloudflare Pages 的 `auris` 项目（`auris-d8k.pages.dev`）：`npm run build:cloud`（在 web/ 里）+ `node site/build.mjs` 生成 `site/dist`，再 `wrangler pages deploy site/dist --project-name auris`。

### 7.1 CI/CD

git.forgotway.com 上现有的 runner：

- `windows-x64`：整个实例共享，auris 现在的 Windows 发版用的就是它；
- `macos-arm64` 和 `linux-x64`：都在 Mac mini 上（Linux 跑在 OrbStack 里），但**只注册到了 specola 组织**。auris 在 forgotway 用户名下，用不了这两个 runner。

需要做的：

1. 在 Mac mini 上为 forgotway 再注册一个 runner（或者改成实例级别），复用 `specola/scripts/ci_forgejo_runner_macos.sh` 和 `ci_forgejo_runner_orbstack.sh`，换一个 runner 名字和 LaunchDaemon 的 label，标签不变。
2. `.forgejo/workflows/cloud.yml`（已写好）：master 上云端、网页或落地页有改动时触发。`api` 任务在 `linux-x64` 上编译 `auris-cloud`，通过只能运行 `auris-deploy` 的部署密钥装到 oracle-test，启动失败自动回滚；`pages` 任务构建网页版和落地页，发布到 Cloudflare Pages。
3. 新增 `.forgejo/workflows/ios.yml`：在 `macos-arm64` 上运行。runner 是 LaunchDaemon，没有登录会话，所以每次任务都要用 `security create-keychain` 临时建一个钥匙串，导入 secret 里的证书和描述文件，签名后上传到 TestFlight（需要付费开发者账号，见第 10 节）。

## 8. 代码结构

```
crates/core      不变，补上：Calibre uuid、rev 的计算、锚点重定位抽成独立函数、tts 拆出 feature
crates/server    桌面版的本地服务；新增 sync 模块（改动标记、cursor、发布书、推送和拉取）
crates/cloud     新增：auris-cloud（axum + tokio-postgres）。不用 sqlx：它的 SQLite 驱动和 core 的 rusqlite 不能共存于一个 Cargo.lock
crates/proto     新增：同步协议和 API 的类型（serde），桌面版和云端共用；iOS 照着写对应的 Codable
web              同一份前端：启动时调用 GET /api/capabilities，按返回结果隐藏桌面专属功能
ios              新增：SwiftUI App，用 XcodeGen 的 project.yml 生成 Xcode 工程，在 Windows 上也能改配置
```

网页版在两个地方用：

- `api.ts` 里书的 key 现在是 `{lib, id}`，需要改成也能接受 `uid` 这种字符串。云端的地址统一用 `/api/books/{uid}`；桌面版保留旧的地址，同时新增 uid 地址。
- 云端只实现网页版播放需要的那部分接口：书、章节、`tts/{seq}`、进度、笔记、语速、音色；`settings`、`libraries`、`papers`、`hp` 先不做。

## 9. iOS App

- **SwiftUI**，最低 iOS 17。用 GRDB 存本地数据（表结构和同步规则与桌面版对应）。
- **播放**：用 AVPlayer 播章节包，按清单里的时间找出当前是哪一句、高亮哪个词。开启后台音频模式，接入 `MPNowPlayingInfoCenter` 和 `MPRemoteCommandCenter`（锁屏、耳机、车机的播放/暂停、上一句/下一句、跳 30 秒）。调速时 `audioTimePitchAlgorithm` 设成 `.timeDomain`，保持原来的音调。
- **离线**：每本书可以「下载全书」或「自动保持后面 N 章」。用 `URLSession` 的后台下载，按章节包下载，系统会接着下完。
- **同步**：用 4.2 节的协议。回到前台时拉一次，用 `BGAppRefreshTask` 在后台刷新。播放进度先写本地，再写 outbox。
- **功能分期**：
  - 第一版：书架、播放、下载、进度和笔记同步；
  - 之后：睡眠定时、CarPlay、锁屏小组件、划词翻译（调用云端 `/translate`）、HappyPath 标词（云端和 happypath 在同一台机器上，直接转发）。
- 开发：在 Mac mini 上用 Xcode 开发和真机调试；CI 构建、上传 TestFlight 用 `macos-arm64` runner。

## 10. 分阶段

| 阶段 | 内容 | 完成后能做什么 |
|---|---|---|
| **P0 基础设施** | 域名 auris.forgotway.com；数据库 auris；每晚备份到 oracle-network；为 forgotway 注册 Mac mini 上的 runner | — |
| **P1 云端和同步** | `crates/cloud` 和 `crates/proto`；桌面版推送书、同步进度和笔记；网页版在线播放（Edge 走云端）；设备 token；`cloud.yml` 自动部署 | 手机先用 Safari 在线听，进度和电脑同步 |
| **P2 精品音频** | 已完成：桌面版把预生成队列里的书已生成的句子编码成 MP3 后上传（`crates/server/src/narration.rs`，每 5 分钟看一次），云端优先播放；磁盘低于 5G 拒收。`clips/premium` 随每晚的 `pg-backup` 同步到 oracle-network（要先做完第 12 节第 3 步）。还没做：章节包、远程预生成队列 | 各端都能听到 Lark 生成的精品朗读 |
| **P3 iOS 第一版** | 书架、章节包播放、锁屏、离线下载、同步；TestFlight | iPhone 上离线连续听书 |
| **P4 扩展** | 接入云端 TTS 服务、睡眠定时、CarPlay、翻译和 HappyPath | — |

P1 完成后就已经能用了：iPhone 上的 Safari 用的是同一个网页版。P3 解决的是锁屏后能不能连续播放，以及能不能离线听。

## 11. 待定

1. **Apple 开发者账号**：有没有付费账号（99 美元/年）？决定 iOS 走 TestFlight，还是只在 Mac mini 上用 Xcode 直接装到手机（免费账号 7 天要重新签名）。
2. **runner**：在 Mac mini 上为 forgotway 再注册一个 runner，还是把 auris 搬进一个组织（比如和 specola 放在一起）？
3. **论文（Zotero）的进度要不要也同步？** 第一版先不做。

已按默认处理：域名用 `auris.forgotway.com`；云端书架按 4.4 节的规则。

P1 已知的不足：

- 书里的插图还没有传到云端，网页版看到的是图片占位。
- 「在别的设备上听到第 N 章，跳过去？」的提示还没做：各设备的位置已经存在 `progress_by_device` 里，但目前是直接用最新的位置。

## 12. 上线步骤

已经做好的：

- **oracle-test**：
  - `auris` 库和角色，另有测试用的 `auris_dev`；
  - 每晚的备份（`pg-backup.timer`，UTC 19:30，脚本和单元文件在 `deploy/`）：数据库转储先留在本机 `/var/backups/pg/`（14 天），再和精品朗读音频一起 rsync 到 oracle-network。**截至 2026-11-07，同步到 oracle-network 每晚都失败（Permission denied），因为下面第 3 步还没做；在那之前，转储和音频都只有 oracle-test 本机这一份。**
  - `auris.service` 已在 127.0.0.1:18097 运行；
  - 第一个管理员账号 `stonejing`；
  - nginx 配置放在 `sites-available/auris`，还没启用。
- **Cloudflare Pages**：`auris` 项目已发布，自定义域名 `auris.forgotway.com` 已添加，等待 DNS。

还要你手动做的：

1. **两条 DNS 记录**（Cloudflare → forgotway.com → DNS，都开启代理/橙色云朵）：
   - `CNAME  auris      →  auris-d8k.pages.dev`
   - `A      auris-api  →  217.142.244.164`
2. **API 的证书**：DNS 生效后，在 oracle-test 上执行：
   ```bash
   sudo certbot certonly --webroot -w /var/www/acme -d auris-api.forgotway.com
   sudo ln -s /etc/nginx/sites-available/auris /etc/nginx/sites-enabled/auris
   sudo nginx -t && sudo systemctl reload nginx
   ```
3. **备份写到 oracle-network**：在 oracle-network 的 `~/.ssh/authorized_keys` 里加一行（只允许往 `~/backups/oracle-test` 写）：
   `command="/usr/bin/rrsync -wo /home/ubuntu/backups/oracle-test",restrict ` 加上 oracle-test 上 `/root/.ssh/backup_ed25519.pub` 的内容。然后在 oracle-test 上执行 `sudo systemctl start pg-backup` 检查一次。
4. **CI**（可选，不做就手动部署）：
   - 在 Mac mini 上为 forgotway 注册 `linux-x64` runner；
   - 在仓库 secret 里放 `ORACLE_TEST_DEPLOY_KEY`（对应的公钥加到 oracle-test 的 `authorized_keys`，前面写 `command="/usr/local/sbin/auris-deploy",restrict `）和 `CLOUDFLARE_API_TOKEN`（Pages: Edit）。
