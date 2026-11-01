# Happy Path：标记「认识」接口

> 状态：提案（2026-11-01），给 Happy Path 实现。Auris 侧等这个接口上线后接入。

## 1. 为什么要这个接口

Auris 读英文书时，会把用户还没学会的词画下划线（`lexicon/status` 返回 unseen / new / learning 的词）。其中有不少词用户其实认识：

- Happy Path 对水平的估计还不准，常见词也判成「不认识」；
- 有些常见词不知怎么进了复习队列（状态 new，但 `likelyKnown: true`）。

用户需要在读书时说一句「这个词我认识」：下划线消失，复习队列里也不再出现。

「用户会哪些词」只记在 Happy Path 里，Auris 不自己存一份认识的词表。所以这件事要由 Happy Path 来记。

现有接口做不到：

- `/study/cards/{id}/suspension`、`/study/review` 只接受网页登录的会话 token，插件密钥（`hp_…`）请求会返回 401 `invalid or expired token`；
- 它们只能操作已经有卡片的词，而 unseen 的词还没有卡片；
- 暂停卡片不等于认识：`lexicon/status` 仍会返回 new。

## 2. 接口

```
POST /api/v1/lexicon/known
Authorization: Bearer hp_…        ← 插件密钥，和 lookup、lexicon/status 一样
Content-Type: application/json
```

请求体：

```json
{
  "language": "en",
  "term": "cavalry",
  "known": true,
  "context": "With an army of ten thousand to fifteen thousand men, including infantry, archers, and cavalry, he marched toward Megiddo.",
  "source": { "type": "book", "title": "The Physics of War", "ref": "calibre:2841/c3#s63" }
}
```

| 字段 | 必填 | 说明 |
|---|---|---|
| `language` | 是 | `en` 或 `ja`，同 `lookup` |
| `term` | 是 | 书里的原样写法（可能是 `cities`、`marched`）。由 Happy Path 还原成原形，规则和 `lookup` 的 `lemma` 相同 |
| `known` | 是 | `true` 标为认识；`false` 撤销，用于用户点错 |
| `context` | 否 | 所在的那一句，最多 1000 字，同 `lookup`。只用来记录，不影响结果 |
| `source` | 否 | 同 `lookup` 的 `source`，用来在 Happy Path 里显示「在哪本书里标的」 |

返回 200，形状和 `lexicon/status` 的单项一致，再加两个字段：

```json
{
  "term": "cavalry",
  "lemma": "cavalry",
  "language": "en",
  "vocabId": "vocab_f0a1908b9cdeca99f917",
  "status": "known",
  "likelyKnown": true,
  "stage": 4,
  "previousStatus": "new"
}
```

- `lemma`：实际被标记的原形（`term` 是 `cities` 时为 `city`）。
- `previousStatus`：标记前的状态。Auris 用它做「撤销」提示。

## 3. 语义

**`known: true`**

| 标记前 | 之后 |
|---|---|
| unseen（没有卡片） | 记为 known，不建复习卡片 |
| new / learning（有卡片） | 卡片移出复习队列，状态变为 known。卡片的复习记录保留，以便撤销 |
| known | 不变（幂等），`previousStatus: "known"` |
| 词库里没有这个词 | 返回 404，`{"error": "term not in lexicon"}` |

**词形：屈折变化算同一个词，词性变化算同一个词族**

| 变化 | 例子 | 标「认识」时 |
|---|---|---|
| 单复数 | city / cities，child / children | 标原形；它的所有屈折形式都返回 known |
| 时态、分词 | march / marched / marching，see / saw / seen | 同上，含不规则动词 |
| 比较级、最高级 | big / bigger / biggest，good / better / best | 同上 |
| 第三人称、所有格 | run / runs，Thutmose's | 同上（所有格 Auris 已先去掉） |
| 词性变化（派生） | happy / happily / happiness，decide / decision，use / useful / useless | 只标被点的那个词。同词族的其他词不直接变成 known，但应提高它们的 `likelyKnown` |
| 同形不同义 | saw（锯子 / see 的过去式），left（左边 / leave 的过去式） | 按 `context` 判断是哪个原形；没有 `context` 时取最常见的那个 |

几点说明：

- **屈折形式**：一律还原成原形再标，书里写的是 `cities`，记到 `city` 上。之后无论书里出现 city 还是 cities，`lexicon/status` 都返回 `known`。
- **派生词**：是真正不同的词，难度可能差很多。比如认识 hard 不代表认识 hardly，认识 decide 也不代表会拼 decision。所以不自动标成认识，只作为「大概率认识」的依据。
- **词族信息**：建议在 `lexicon/status` 的每一项里加 `family`（词族的原形，比如 happiness → happy）和 `familyKnown`（同词族里是否已有词被标为认识）。Auris 可以据此少画一些线，但最终怎么判断仍以 Happy Path 为准。
- **同一个词的不同词性**：比如 increase 作名词和作动词，按同一个词处理，不分开标。

**`known: false`**：撤销最近一次「认识」标记，回到 `previousStatus` 记录的状态（原来有卡片就恢复卡片和它的复习进度，原来是 unseen 就回到 unseen）。对没被标过的词调用时，什么都不做，返回当前状态。

**对其他接口的影响**

- `lexicon/status`、`lookup`：对这个词（以及 `term` 为它的屈折形式时）返回 `status: "known"`。
- `study/due` 等复习接口：不再出现这个词。
- 水平估计：「用户认识一个 stage N 的词」是一条有用的观察，建议计入 `observations`，用来校准 `likelyKnown`。撤销时同时撤回这条观察。

**限制**：计入现有的每分钟 120 次限额。用户是手动一个个点，不需要批量版本。

## 4. 错误

沿用现有格式 `{"error": "…"}`：

| HTTP | 情况 |
|---|---|
| 400 | `language` 不支持、`term` 为空或超过 100 字 |
| 401 | 密钥无效或已吊销 |
| 404 | 词库里没有这个词 |
| 429 | 超过每分钟 120 次 |

## 5. Auris 侧（接口上线后做）

1. 后端加 `POST /api/hp/known`，请求体为 `{book, seq, term, known}`，由服务端补上 `context` 和 `source`，再转发给 Happy Path，和 `/api/hp/lookup` 的做法一样。密钥不出后端。
2. 清掉这一章在服务端的生词缓存（`hp_marks`，10 分钟），下次请求会重新计算。
3. 查词卡片里加「我认识」按钮。点了以后，立即从本章生词表里去掉这个词和同原形的写法（`lemma`），下划线马上消失。按钮变成「撤销」，再点一次就发 `known: false`。
4. Happy Path 连不上时不排队重发，直接提示失败：标认识是用户当场确认的动作，过后补发反而让人困惑。

## 6. 验收

用插件密钥：

```bash
curl -X POST https://retroword.stonejing.com/api/v1/lexicon/known \
  -H "Authorization: Bearer hp_…" -H "Content-Type: application/json" \
  -d '{"language":"en","term":"cities","known":true}'
```

1. 返回 200，`lemma` 为 `city`，`status` 为 `known`。
2. 随后 `lexicon/status` 查 `city` 和 `cities`，都返回 `known`。同样地，标 `marched` 后 `march`、`marches`、`marching` 都是 known；标 `saw`（带 context "He saw the city."）后 `see`、`seen` 是 known，而名词 saw 不受影响。
3. 标 `happy` 后，`happiness` 的状态不变（不是 known），但它的 `likelyKnown` 变为 true，`familyKnown` 为 true。
4. 对一个状态为 new 的词标认识后，它不再出现在 `study/due` 里；用 `known: false` 撤销后，它带着原来的复习进度回到队列。
5. 重复标同一个词，结果不变。
6. 网页登录的会话 token 也能调用（Happy Path 自己的界面以后也可以加这个按钮）。
