# magpie-status

magpie 网关的路由状态，实时显示在状态栏上——一个 Rust 二进制，两种形态：

- **裸命令**（无参数）：状态栏的前台命令。状态栏程序的 JSON 状态从 stdin 进来（带着 `session_id`；Claude Code 的 statusline 输入即此形状），向 daemon 查询本会话的一行状态，输出到 stdout。一次 socket 连接，不碰文件、不上网络：2 毫秒以内。
- **`daemon`**：持有到网关 `/v1/magpie/route-events` 的一条 SSE 连接，把每个会话的行保存在内存里，通过 **Unix socket**（Linux 是抽象名，macOS 是 `$TMPDIR` 下的 socket 文件——见[平台](#平台)）应答裸命令。裸命令发现 daemon 死了会自行拉起——状态栏的反复调用本身就是看门狗。

任何数据都不落盘。状态只活在 daemon 的内存里；进程间通道是 Unix socket，Linux 上是内核里的一个抽象名（无路径、无文件），macOS 上是用户私有 `$TMPDIR` 里的 socket 文件。`connect` 就是存活探针，而且只应答本 uid 的进程（Linux `SO_PEERCRED`，macOS `LOCAL_PEERCRED`）。

## 这一行显示什么

行显示什么由 `config.toml` 里你的配置决定：`[style] order` 挑字段和顺序，`[style.<字段>] prefix`/`suffix` 装扮每个字段的值。不写进 `order` 的字段永不显示（这就是隐藏一个字段的方式）；`prefix`/`suffix` 只在字段确实显示时才包住值——估算还是 0、没发生重试、没有错误，前后缀都不出现。值是裸的：每个词和单位（`tok`、`tok/s`、`attempt`、`error:`）都在前后缀里，所以一个字段想怎么读都行。缺的键保持出厂样式——只写一半的表保留另一半的默认（`[style.tok] prefix = " ~ "` 单写时 `suffix = " tok"` 不变）。

同一个请求，几种配置对应的样子：

**出厂配置**（完整的字段表和图标）：

```toml
[style]
order = ["phase", "kind", "provider", "model", "bytes", "tok", "attempt", "fallback", "ttft", "tps", "total", "error"]

[style.kind]     # 请求的用途在网关知道时才有
prefix = " ("
suffix = ")"
[style.provider]
prefix = ": "
[style.model]
prefix = "/"
[style.bytes]
prefix = " 󰳿 "
[style.tok]
prefix = " ≈ "
suffix = " tok"
[style.attempt]
prefix = " · "
[style.fallback]
prefix = " · "
[style.ttft]
prefix = " 󰉑 "
[style.tps]
prefix = " 󰓅 "
suffix = " tok/s"
[style.total]
prefix = " 󰎄 "
[style.error]
prefix = " · "
```

```text
started 󰳿 0 B
attempt: anthropic/claude-opus-5-5 󰳿 0 B
responding: anthropic/claude-opus-5-5 󰳿 12.1 KB ≈ 234 tok 󰉑 1.9s 󰓅 162 tok/s
attempt_done: anthropic/claude-opus-5-5 󰳿 21.5 KB ≈ 480 tok · attempt 2 · fallback 󰉑 0.8s 󰓅 152 tok/s 󰎄 2.8s · error: quota used up
done: anthropic/claude-opus-5-5 󰳿 12.1 KB ≈ 234 tok 󰉑 1.9s 󰓅 162 tok/s 󰎄 3.4s
done (compact): anthropic/claude-opus-5-5 󰳿 12.1 KB ≈ 234 tok 󰉑 1.9s 󰓅 162 tok/s 󰎄 3.4s
dropped: anthropic/claude-opus-5-5 󰳿 12.1 KB ≈ 234 tok 󰉑 1.9s 󰓅 162 tok/s 󰎄 3.4s
```

**只看核心数字**（去掉 provider/model，图标换成普通单位）：

```toml
[style]
order = ["phase", "bytes", "tok", "ttft", "tps", "total"]

[style.bytes]
prefix = " "
suffix = ""
[style.tok]
prefix = " ≈ "
suffix = " tok"
[style.ttft]
prefix = "  "
suffix = ""
[style.tps]
prefix = " @ "
suffix = " tok/s"
[style.total]
prefix = "  "
suffix = ""
```

```text
responding 12.1 KB ≈ 234 tok 1.9s @ 162 tok/s 3.4s
```

**极简**（只留 phase 和字节数，状态栏自己配色和措辞——或者干脆用 `fields` 把每个字段摆成自己的状态项，见[下文](#fields每个字段一个状态项)）：

```toml
[style]
order = ["phase", "bytes"]

[style.bytes]
prefix = " "
suffix = ""
```

```text
responding 12.1 KB
```

子代理行用同样形状的 `[subagent]` 表单独配置，见[子代理行](#子代理行)。

字段本身的语义，无论怎么摆：

- phase 是网关自己的原文（`started`/`attempt`/`responding`/`attempt_done`/`done`/`dropped`），不翻译；
- 字节数恒显示；网关学到该 provider/model 的速率后 token 估算值随行显示（原始数字，`2300 tok`，绝不写 `2.3k`）；
- `attempt`/`fallback` 只在发生过重试后出现；
- `󰉑` 是首内容字节耗时，`󰓅` 是生成速率（估算值除以总时长减 ttft）——只有流式回复有这两个数，回复还在流时显示运行中的速率（时长取内容最后到达时刻，因为网关在 `done` 前不报总时长）；
- `󰎄` 是请求（或已结束的 try）的墙钟时长；非流式请求只有字节数和总时长；
- `error` 是最后一次 try 的错误文本，超过 `error_max_chars` 字符时截断（0 = 全文保留）；
- 已完成的请求保留其行（`done`/`dropped`），直到该会话的下一个请求替换它；
- 会话还没有请求时——或 daemon 重启丢了它的行——读 `placeholder`：一个模板，**每个新会话只从网关读一次**（从不轮询），配置在 `[style.placeholder] template`。变量 `{1d}`、`{7d}`、`{30d}`、`{60d}`、`{90d}` 是这些天内的 token 与花费，来自**一次** `GET /v1/magpie/usage?period=last:2160h`（90 天，按天分桶）。token 是 `input + output + cache_read`，百万级一位小数、过十亿两位小数；花费一位小数。尾零去掉：`$236.0` 读作 `$236`，`36.0M` 读作 `36M`。日志短于窗口时按已有天数求和。` · ` 之间有变量未应答的整段丢弃，所以网关不可达时只剩模板里的字面文字；`template = ""` 什么都不显示；无变量的模板（`idle`）按原文显示、不产生任何读取；
- 只有显示过回复或失败过的请求才上状态行：安静的非流式成功（Claude Code 的标题辅助调用）永远不碰这一行，上一个真实回复的总量因此保得住。同一条规则意味着真实请求的 `started`/`attempt` 阶段只在首个内容出现后才显示（feed 在那之前分不出两者）。

样式随 daemon（重）连接时和其余配置一起读取——`magpie-status restart` 立即生效。渲染路径本身从不读 config.toml。

本工具面向打了补丁的网关（[cli-tools/magpie](https://github.com/zydou/cli-tools/tree/main/magpie)）：那里的 route-events feed 会说出每条路由的 session、它所属的 Claude Code 子代理、try 的错误文本，并在回复流式进行时以 `route_progress` 事件给出运行中的字节数 / token 估算值，还携带座位身份和 try 的实际参数（账号、effort、精确 token 计数等，见[字段清单](#字段清单)）。对未打补丁的网关没有回退——它不说 session，映射表就一直是空的，状态项就一直空白。这是两个版本不匹配时最诚实的答案。

## 字段清单

29 个字段。`[style] order` 的名字、`fields` 子命令的名字、模板里的 `{field}` 用的都是下表左列的名字。一个字段不显示（估算值还是 0、没发生重试、没有错误、计数是 0）时就是没有这个值：列表里被丢弃、模板里是空变量——状态项宁可空白也不给错的数。

### 请求标识

| 字段       | 含义                                                                                     | 示例值 |
| ---------- | ---------------------------------------------------------------------------------------- | ------ |
| `phase`    | 网关原始阶段：`started` / `attempt` / `responding` / `attempt_done` / `done` / `dropped` | `done` |
| `kind`     | 请求用途，网关知道时才有                                                                 | `compact` |
| `provider` | 路由到的服务提供方                                                                       | `anthropic` |
| `model`    | 实际应答的模型                                                                           | `claude-opus-5-5` |

### 流量与进度（流式回复的运行值）

| 字段    | 含义                                                                 | 示例值 |
| ------- | -------------------------------------------------------------------- | ------ |
| `bytes` | 回复字节数，自动换单位（B 整数，KB 一位小数，MB 两位小数，尾零去掉） | `19 KB` |
| `tok`   | 运行中的 token 估算（网关按学到的速率估）                            | `129`  |
| `ttft`  | 首内容字节耗时                                                       | `2.1s` |
| `tps`   | 生成速率 = 估算 token ÷ (总时长 − ttft)，流式中是运行值              | `151`  |
| `total` | 请求总耗时（`done` 后是最终值）                                      | `3.9s` |

### 重试与错误

| 字段        | 含义                                        | 示例值 |
| ----------- | ------------------------------------------- | ------ |
| `attempt`   | 第几次尝试，>1 才显示                       | `2`    |
| `fallback`  | 是否走了回退路由（固定显示 `fallback`）     | `fallback` |
| `error`     | 上次 try 的错误文本，`error_max_chars` 截断 | `quota used up` |
| `restWhy`   | 前一个座位为何冷却（429 之类）              | `failQuota` |
| `restUntil` | 冷却到何时（RFC 3339）                      | `2026-12-06T05:23:29Z` |

### 座位身份

| 字段       | 含义                                                                                                                   | 示例值 |
| ---------- | ---------------------------------------------------------------------------------------------------------------------- | ------ |
| `account`  | 应答的账号或 key 的名字——账号显示 magpie 后台起的**自定义名**（起过名就是它，没起过才是原始标识），key 座位显示 key 名 | `seat-two` |
| `seatUser` | 座位的真实登录身份，其 account 名只是标签时才有（Codex 自带的登录）                                                    | `someone@id.vendor` |

### try 的实际参数

| 字段       | 含义                                                                | 示例值 |
| ---------- | ------------------------------------------------------------------- | ------ |
| `effort`   | 推理力度                                                            | `max`  |
| `tier`     | 服务层级（`fast` / `ultrafast` / `default`）                        | `default` |
| `wire`     | 实际出站的模型 id，与 `model` 不同时才有（改名或映射过的模型）      | `claude-opus-5-5-1017` |
| `upstream` | 聚合器说它背后真正应答的提供方（OpenRouter 的 DeepInfra、Novita……） | `vendor-x` |

### 精确 token 计数与总时长（`done` 后网关数出来的）

| 字段         | 含义                   | 示例值 |
| ------------ | ---------------------- | ------ |
| `inTok`      | 该 try 的输入 token 数 | `306`  |
| `outTok`     | 输出 token 数          | `188`  |
| `cacheRead`  | 缓存读取 token 数      | `280896` |
| `cacheWrite` | 缓存写入 token 数      | `0`（为 0 不显示） |

这 5 个数字在显示之后一直留在状态栏上，直到下一轮请求完成、新的数字替换它们——下一轮流式进行中，行上同时是新请求的运行值（bytes/tok/tps）和上一轮的完成统计。daemon 重启除外：内存里没有行可借，流式之前它们是空的。

### 路由与客户端

| 字段     | 含义                                   | 示例值 |
| -------- | -------------------------------------- | ------ |
| `group`  | 命中的路由分组名，模型解析到分组时才有 | `my-group` |
| `rule`   | 分组内命中的规则序号，从 1 数          | `3`    |
| `client` | 发请求的客户端（IP 或名字）            | `claude-code` |

### 占位

| 字段          | 含义                                   | 示例值 |
| ------------- | -------------------------------------- | ------ |
| `placeholder` | 会话还没有请求时的问候行（模板见上文） | `magpie · 1d 188M Tokens $2.4 / 7d …` |

## fields：每个字段一个状态项

`magpie-status fields <字段,字段,…>` 读同一行、只取那些字段：每个字段**按 `[style.<字段>]` 的 prefix/suffix 装扮**，然后直接拼接——**连接处不加任何字符**，分隔符由你在前后缀（或模板）里自己写。装扮和裸命令整行是同一份，改一处两处都变。整行装扮版来自裸命令（无参数），stdin 和 daemon 都一样。子代理行的选择按 `[subagent]` 表装扮。

```sh
# 出厂装扮下（provider 前缀 ": "、model 前缀 "/"、bytes 前缀 " 󰳿 "
# 自带空格，tok 前后缀 " ≈ " / " tok"）：
magpie-status fields phase,provider,model,bytes,tok
# responding: anthropic/claude-opus-5-5 󰳿 12.1 KB ≈ 234 tok
magpie-status fields placeholder
# magpie · 1d 188M Tokens $2.4 / 7d …
```

- 不显示的字段从连接里丢弃，不是补零——状态项宁可空白也不出错；
- 列表里的 `placeholder` 是会话的问候：还没有请求时它就是整个答案（裸命令会给的同一个模板），有行之后读作空；
- 不认识的名字被丢弃；上面[字段清单](#字段清单)里的全部字段都可用。

想要纯裸值（让状态栏程序自己措辞）：给字段配上空前缀后缀（`[style.bytes] prefix = ""`），或直接用模板（见下）。注意出厂前后缀自带空格（如 bytes 的 `" 󰳿 "`）——你自己的配置想要字段间有空格，就把空格写进前后缀（`[style.model] prefix = " /"`），连接处不会替你加。

选择也可以是一个**模板**——`{provider}/{model}`——每个 `{field}` 是该字段的裸值，其余字符原样输出：

```sh
magpie-status fields '{provider}/{model}'           # anthropic/claude-opus-5-5
magpie-status fields '{phase}: {provider}/{model}'  # responding: anthropic/claude-opus-5-5
magpie-status fields '{provider}/{model} ({account})'  # anthropic/claude-opus-5-5 (seat-two)
```

- 模板里的 `{field}` 是**裸值**，不套装扮——模板本身就是你的措辞，`[style]` 不掺和；不显示的字段其变量为空——周围的文字保留，所以没有 model 时 `{provider}/{model}` 读作 `anthropic/`；
- 不认识的名字原样保留（`{nope}` 明显是错的）；`{placeholder}` 是问候——会话没有行时整个应答，有了就为空；
- 未闭合的 `{` 到行尾都是字面文字；
- 网关自己的数字（`{1d}`……`{90d}`、`{placeholder}`）在有行时也能用，来自问候同一个读取。

一个状态栏要给每个字段自己的颜色和图标，就把同一命令配成多个调用、各带各的 `fields` 参数——每次调用的输出各自独立，互不影响。措辞放在哪边自己选：magpie-status 的 prefix/suffix（列表模式也生效），或状态栏程序自己的格式化——选一边就好，两边都写会叠两层（`≈ 163 tok` 再被格式化包一层 `≈ 163 tok tok`）。

## 子代理行

请求是子代理发的时，行也跟着分开：daemon 在会话自己的行旁边给每个子代理存一行——子代理的行只跟随子代理自己的请求，主会话的行只跟随对话本身的回合。子代理由 stdin 里的 `tasks[0].id` 认出（恰好一个任务时），多个运行中的子代理互不串行。

子代理行用独立的样式表 `[subagent]`，和 `[style]` 一样的 order / prefix / suffix 形状——不写进 order 的字段不显示：

```toml
[subagent]
order = ["phase", "bytes", "tok", "tps", "error"]

[subagent.bytes]
prefix = " 󰳿 "
[subagent.tok]
prefix = " ≈ "
```

这也是出厂的子代理样式：字段比会话行少，任务行自己会报模型和耗时。子代理行没有 placeholder——它的第一个请求来之前什么都不显示，Claude Code 保留自己的行文字；已完成的请求保留到子代理的下一个请求。

## 安装

```sh
cargo build --release
cp target/release/magpie-status ~/bin/

mkdir -p ~/.config/magpie-status
# config.toml: base_url = 网关地址，key = 一个只读网关 key
cp config.example.toml ~/.config/magpie-status/config.toml
$EDITOR ~/.config/magpie-status/config.toml

magpie-status ensure    # 启动 daemon
```

feed 是只读 key 的地盘：这个 key 花不了钱、够不到模型。把状态栏程序的自定义命令指到这个二进制：裸命令读 stdin、打印行，任何能跑外部命令的状态栏都能用。

行只活在 daemon 的内存里，所以 daemon 重启（升级、崩溃、重启机器）会丢掉所有会话的 `done`/`dropped` 行：每个窗口读 `placeholder`，直到那个会话发出下一个请求。重连时拿的 snapshot 只说此刻在跑的请求，所以找不回已完成的行——这是设计，没有任何行写盘去活过重启。

## 平台

Linux x86_64/aarch64（musl 为主，gnu 兜底）和 macOS 13+（arm64 与 x86_64）：

|       | 端点                                            | 单实例门 |
| ----- | ----------------------------------------------- | -------- |
| Linux | 抽象名 `\0magpie-status-<uid>`——无文件无路径    | 抽象 `bind` 本身（原子，随进程消失） |
| macOS | 用户私有 `$TMPDIR` 里的 socket 文件（0600），空 | 兄弟 lock 文件上的 `flock`（随进程消失），然后 bind |

macOS 上被 SIGKILL 的 daemon 会在 `$TMPDIR` 留一个空 socket 文件；下一个 daemon 拿到 flock 后替换它，`$TMPDIR` 系统自清。

全目标构建：

```sh
cargo build --release                                        # 本机
cargo zigbuild --release --locked --target x86_64-unknown-linux-musl
MACOSX_DEPLOYMENT_TARGET=13.0 cargo zigbuild --release --locked --target aarch64-apple-darwin
MACOSX_DEPLOYMENT_TARGET=13.0 cargo zigbuild --release --locked --target x86_64-apple-darwin
```

`.github/workflows/release.yml` 按目标构建、测试并发布全部产物。

## 命令

```sh
cargo test && cargo clippy --all-targets && cargo build --release
```

```text
(无参数)   状态栏的读取：本会话装扮好的整行（order/prefix/suffix 版），来自 daemon；
           stdin 没有会话 id 时什么都不输出
fields     同一读取，只取命名的字段：装扮值直接拼接，或模板
daemon     前台跑 SSE feed（开发用）
ensure     daemon 没在跑就启动（看门狗的路径）
stop       停掉在跑的 daemon
restart    停掉并拉起一个新的
status     报告 daemon 是否在跑，和它最近的日志
version    打印版本
```

## 调试

daemon 把 JSONL 日志写到 stderr 并在内存里保留最近 200 行。前台 `daemon` 直接打印到终端；`status` 向运行中的 daemon 要它的环并打印。没有日志文件要找、要轮转。`status` 也报 pid，从 daemon 经同一 socket 读到——connect 就是存活探针，因为 socket 名只在进程活着时存在。
