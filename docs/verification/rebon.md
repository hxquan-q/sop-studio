# Rebon Agent 运行时验收

结论：自建 Rebon **1.33.0.1**（上游 v1.33.0 加上下表补丁）以 ACP 模式作 Agent 运行时可用。在应用的启动方式下（`crates/sop-agent`），白名单内的查询工具执行 1 次，名单外工具和子 Agent 被请求后都没有执行，额外的指令、技能、记忆、钩子不会从工作目录上级或使用者主目录读进来，一轮会话只连本机。MCP 工具返回的图片以图片块送达模型。真实模型能否认出图片内容还没测：阶段 0 只用本地模拟提供方，结果取决于所选模型是否支持图片输入。

应用里的 Agent 是[对话派活](../agent-chat.md)的常驻会话：每段对话的主 Agent 和每个子 Agent 各起一个 `rebon --acp` 进程（`crates/sop-agent/src/session.rs`），由对话运行时（`crates/sop-server/src/runtime.rs`）启停。它只经 Studio 工具读写，写入都是草稿，不能确认草稿、署名或放行。原来工序页里逐页问答的面板、它的接口、`sop serve` 的 `--agent-profile` 参数和只读查询服务 `mcp-lookup` 已删除。模型不可用时只有对话不能用，导入、出 Excel、复审、署名照常。对话依赖的运行时行为见“对话式 Agent 用到的运行时行为（阶段 0 实测）”，验收结果见[对话派活验收](agent-chat.md)。

## 固定的构件

| 构件 | 版本 | 大小 | SHA-256 |
|---|---|---|---|
| Release 压缩包 `rebon-1.33.0.1-windows-x64.zip` | `studio-v1.33.0.1` | 43,290,089 B | `cc39334127600259a1eb7f49ed75b1cbd608907d5f46e1a2068ae3fc8b8900aa` |
| 其中的 `rebon.exe` | 自报 `rebon 1.33.0` | 123,515,904 B | `fdec650494f1b20c28061351e1130f4800aff1db793aabb0c6d30746cf185e1d` |

- 源码在 `hxquan-q/Rebon-Code` 的 `studio` 分支，基线是上游标签 v1.33.0（提交 `20cf4807d345568df509e087be4ee7f22cf11a9c`），Release 构建自 `1c8f8272dbd2a067b0b90ed9d990ebf93f18ea84`。上游 GitHub Releases 上没有 CLI 的发行包（`app-v*` 是桌面应用），所以自建。
- exe 没有 Authenticode 签名，打包时按上表 SHA-256 校验，不一致就中止。
- 分发时附上压缩包里与 exe 同级的 `LICENSE`、`NOTICE`、`THIRD_PARTY_NOTICES.txt`。

相对上游的补丁：

| 提交 | 改动 | 对应用的作用 |
|---|---|---|
| `def835c` | 子 Agent 的工具集也和 `REBON_ALLOW_TOOLS`、`REBON_DENY_TOOLS` 取交集 | 子 Agent 拿不到名单外的工具 |
| `d21149b` | MCP 结果里的图片投影成文字块加图片块送给模型；纯文字结果保留原来的 JSON 外壳 | 截图类工具的图片能被视觉模型看到 |
| `4b5a919`、`cdaa88d` | 权限确认包装层转发工具自己的结果投影，并改上游测试的断言 | 上一条在需要确认的工具上也生效。Bash、PowerShell 的结果也随之以精简纯文本送给模型，和上游不同；应用不放行 shell，不受影响 |
| `9044d01` | 本轮没有 `Skill` 工具时不发技能清单 | 白名单不含 `Skill` 时，提示词里不再列出用不了的技能 |

CI 是 fork 里的 `.github/workflows/studio.yml`：Ubuntu 上跑 `rebon-harness`、`rebon-plugin-mcp`、`rebon-session-runtime`、`rebon-core`、`rebon-acp`、`rebon-cli`、`rebon-plugin-skill` 7 个 crate 的测试，跳过一条与补丁无关、会因 stdin 竞态失败的状态栏测试（`command_stderr_is_ignored_when_stdout_is_valid`）；Windows 上 release 构建 `rebon-cli`，打 zip 并写 `SHA256SUMS.txt`；推 `studio-v*` 标签时把两者发布为 Release。

对照：上游 npm 包。npm 的 `bin` 和原生包的 `postinstall` 会把 payload 复制进 `%LOCALAPPDATA%\rebon`，设置相应环境变量时还会注册计划任务，所以应用不走 npm。

| 构件 | 版本 | 摘要 |
|---|---|---|
| npm 启动包 `@rebon/cli` | 1.33.0，9,856 B | `sha512-gav8I099uVkfN+Tz20dc6zDWZVtrpw8ZTMVv4WsjSGaLLLkJ1TlEjCjxfhhueFiujCO9083G93nFjabufKyg/w==` |
| Windows 原生包 `@rebon/cli-win32-x64` | 1.33.0，61,529,241 B | `sha512-gAJyEhnFI5Ip1z+lPdzMHTniGAzOLgc53c4FDhHEaBoKr9QAl20Rx4rN7YufaGhthCAEzDEgbVXZz8SGc5W8AQ==` |
| 其中的 `payload/rebon.exe` | `rebon 1.33.0`，123,512,832 B | SHA-256 `d4c825f2fb056aa194e9727fda1f3b3dbc6895c7dfbc1672a518d4a49f094cac` |

## 应用怎样启动 Rebon

每个 Agent 一个档案目录，由应用独占（`Profile::for_agent`，`crates/sop-agent/src/profile.rs`）：

```text
<对话目录>/conversations/<对话>/agents/<Agent>/
  config/                    REBON_CONFIG_DIR：config.json、settings.json、工作说明 REBON.md
  config/workspaces/studio/  子进程工作目录，保持为空
  home/、tmp/                子进程的主目录和临时目录
  session.json               会话编号，重启进程时用来 session/load
```

工作目录必须放在 `REBON_CONFIG_DIR` 下。放在别处时，实测（工作目录在主目录下）主目录和上级目录里的 `REBON.md`、`.rebon/REBON.md`、`.rebon/rules` 都会进入提示词；放在配置目录下时，主目录和上级目录里放的 32 个诱饵标记一个都没被读到。Rebon 每次运行都会在工作目录建 `.rebon` 并写入调度锁 `.scheduler.lock`，应用只放行这一个文件。工作目录里出现 `REBON.md`、`REBON.local.md`，或 `.rebon` 里有其他条目时，应用拒绝启动这个 Agent，这一轮记为失败。

每次启动进程前，应用按设置整份重写配置（`Profile::write_agent_config`）：

- `config.json`：只有一个名为 `studio` 的提供方和本轮所用的一个模型，写明 `contextWindow` 和 `maxOutputTokens`；`subAgentsEnabled:false`、`claudeCodexFallbackEnabled:false`、`updates.disabled:true`、工作目录的信任项（正斜杠、小写）；不写 `mcpServers`。
- `settings.json`：只有 `plugins.updater.enabled:false`、`autoMemoryEnabled:false`。删掉 `settings.local.json`、`providers/` 和 `config.json.bak-provider-store`，Rebon 首次启动后会以迁到 `providers/` 的那份提供方为准。
- `REBON.md`：工作说明，主 Agent 和子 Agent 各一份（`crates/sop-server/guides/`）。

子进程环境从空白重建（`child_env`，`crates/sop-agent/src/acp.rs`）：只带 `SystemRoot`、`WINDIR`、`ComSpec`、`PATHEXT`、系统目录组成的 `PATH`、代理变量和补上本机的 `NO_PROXY`，再指定 `HOME`、`USERPROFILE`、`APPDATA`、`LOCALAPPDATA`、`TEMP`、`TMP`、`REBON_CONFIG_DIR`，以及：

```text
REBON_ALLOW_TOOLS=mcp__studio__list_projects,mcp__studio__project,…（这个 Agent 能用的 Studio 工具）
REBON_DISABLE_AUTO_MEMORY=1
REBON_MODEL_TABLE_URL=http://127.0.0.1:9/models
```

`REBON_ALLOW_TOOLS` 不能为空：空值不等于禁止全部工具。名单只做完全匹配，`REBON_DENY_TOOLS` 优先；写通配符时一个工具都不给。子 Agent 不继承钩子；从 1.33.0.1 起它的工具集也和两个名单取交集（`def835c`）。应用仍不放行 `Agent` 和 `TaskCreate`，子 Agent 由应用自己起进程。

进程常驻，ACP 顺序：`initialize` → 有 `session.json` 时 `session/load`，否则 `session/new`（只挂 `studio` 一个 MCP 服务，路径和令牌头按 Agent 区分）→ 每轮一个 `session/prompt` → 对 `session/request_permission`，放行名单里的 Studio 工具答 `allow_once`，其余答 `reject_once`（找不到对应选项时答 `cancelled`）→ 停止时以通知形式发 `session/cancel`（不带 `id`）。每次请求给的选项是 `allow_once`、`allow_always`、`allow_always_generalized`、`reject_once`。从不选两种 `allow_always`（泛化的那种会放行同一 MCP 服务的全部工具），也不调用 `session/set_config_option` 放宽权限。

Rebon 正常退出时不回收它起的 `__mcp-host` 和 MCP 服务进程。主 Agent 空闲超时、换模型或服务设置、停止后宽限期内没停下，以及子 Agent 答完时，应用用 `taskkill /T /F` 结束整棵进程树。

## 实测结果

以下用 Release 压缩包里的 exe 跑。探针用本地 OpenAI 兼容提供方按脚本下发工具调用，不依赖模型“愿不愿意调”；本地代理一律返回 403 并记录目标；采样器跟踪整棵进程树和 TCP/UDP 表。

| 项目 | 结论 | 证据 |
|---|---|---|
| 白名单 | 通过 | 发给模型的工具列表只有 `mcp__studio__lookup`；它执行 1 次并返回本次随机标记。名单外的 `ping` 被请求后收到 ``tool `mcp__studio__ping` is not available in this session``，服务端计数 0，也没触发权限请求 |
| 子 Agent | 通过（限上述白名单） | `Agent`、`TaskCreate` 都被拒；提供方没收到子 Agent 的请求；进程树里只有主进程和它起的 MCP 宿主（`rebon.exe __mcp-host`），没有子 Agent 进程 |
| 读取来源 | 通过（工作目录在配置目录下） | 配置目录的指令（`REBON.md`）和记忆标记进入请求；白名单里没有 `Skill`、`Agent` 时，技能、命令和子 Agent 定义都不进请求（技能清单的省略来自 `9044d01`）；主目录和上级目录的 32 个标记都没读到；只有配置目录的钩子触发 |
| 网络 | 通过（模型写明两项上限） | 代理日志为空，只有本机提供方和 `__mcp-host` 的 loopback 连接，没有 UDP。不写两项上限时，即使关了更新，启动也会连 `reboncode.ai:443` 查模型参数表 |
| 图片 | 送达通过 | 每个请求都带 `image_url` data URL，base64 与发送内容逐字一致；图中标记没有以文字出现 |

上表是阶段 0 用当时的逐页问答（只放行一个查询工具 `lookup`）测的，那套问答和它的 `agent_live` 测试已删除。现在的启动方式沿用同一套档案隔离和环境变量，放行名单换成对话里的 Studio 工具。

## 应用里的对话

对话接口在 `crates/sop-server/src/chat_api.rs`（`/api/chat/*`、`/api/conversations/*`、`/api/turns/*`），运行时在 `crates/sop-server/src/runtime.rs`，Studio 工具在 `crates/sop-server/src/mcp.rs`。启动 `sop serve` 时同时给出 `--rebon` 和 `--chat` 才启用对话，否则对话接口回 503，其余接口照常。自动化测试用 `sop-agent` 的 `fake` 特性代替 Rebon（`crates/sop-server/tests/chat.rs`），用真实 Rebon 的界面实测见[对话派活验收](agent-chat.md)。

## 对话式 Agent 用到的运行时行为（阶段 0 实测）

[对话派活](../agent-chat.md)要把 Rebon 当常驻会话用：多轮、插话、续接、换模型、读图、子 Agent。阶段 0 用同一套探针逐项测了这些行为，右列是应用接入时的用法。

| 项目 | 实测行为 | 应用怎么用 |
|---|---|---|
| 工作说明 | 配置目录的 `REBON.md` 每轮以 `<runtime_context>` 块送到模型，不在 system 提示词里；MCP 服务在 `initialize` 返回的 `instructions` 不进请求 | “怎么做一本 SOP”写进配置目录的 `REBON.md`；规则不放在 MCP 的 instructions 里 |
| 技能清单 | 白名单不含 `Skill` 时请求里没有技能清单；补丁前的构建每个请求都带 | 不放行 `Skill`，流程知识放进工作说明 |
| 工具放行 | 默认权限模式下，每个 MCP 工具执行前都发 `session/request_permission`，只读工具也不例外。答 `reject_once` 时工具不执行，模型只收到“用户选择改为讨论”的拒绝 | 应用自己应答，对白名单内的工具一律答 `allow_once`。当前模式和流程这一步能不能写，由 Studio 在 MCP 服务端判定，挡下时把原因和缺什么作为工具结果返回 |
| MCP 连接 | 请求带 `mcp-session-id`、配置里的令牌头和 `Accept: application/json, text/event-stream`；同一进程的两个会话挂 `/mcp/conv1/a`、`/mcp/conv1/b`，各分到一个 sid；`session/load` 后重新 `initialize` | 每个 Agent 一条 MCP 路径和一个令牌，服务端据此记执行者（哪个模型、哪一轮、哪个子 Agent） |
| 恢复 | `session/load` 可用，也支持列出会话；load 时不向客户端回放历史，下一次模型请求带完整历史。会话文件写在配置目录的 `projects/<工作目录名>/` 下（jsonl、meta.json、file-history） | 关掉再开用 `session/load` 续接；界面历史只从 Studio 的事件表渲染 |
| 并发 | 同一进程里两个会话的模型请求串行 | 主 Agent 和每个子 Agent 各起一个进程 |
| 上下文整理 | 上一次请求上报 90,000 / 100,000 token 后，下一轮先自动整理：`compacting_started`（`manual:false`，整理前 12 条消息）→ `compacting_done`（整理后 6 条，调用模型写摘要） | 对话里显示“已整理上下文”；任务账本在 Studio，整理后 Agent 从未完成的一项接着做 |
| 记忆 | 不设 `REBON_DISABLE_AUTO_MEMORY` 时用户记忆进入请求，设为 `1` 后不进入。配置目录还会写入 `cache/skill-bundles`、`config.json.bak-provider-store`、`providers/*.json`、`projects/` 下的句柄 | 设 `REBON_DISABLE_AUTO_MEMORY=1`；配置目录按 Agent 隔离。还没有删除对话的功能，这些文件一直留着 |
| 模型表 | `REBON_MODEL_TABLE_URL` 生效：config.json 不写上限时，启动时取这个地址并写入 `cache/models.json`，主请求的 `max_tokens` 用表里的 `limit.output`（实测 7777） | 上下文窗口和最大输出由设置写进 config.json；模型表地址仍指向本机空端口，只防外连 |
| 子 Agent 开关 | `subAgentsEnabled:false` 时工具列表里没有 `Agent`；不设白名单时其余工具为 `Read`、`Write`、`Edit`、`Glob`、`Grep`、`PowerShell`、`ShellOutput`、`ShellStop`、`ToolSearch`、`InvokeDeferredTool`、`AskUserQuestion`、`SaveMemory`、`ExitPlanMode`、`Skill`、`TaskCreate`、`TaskGet`、`TaskList`、`TaskUpdate` 和 MCP 工具；默认配置多一个 `Agent` | 写 `subAgentsEnabled:false`，白名单只放 Studio 工具 |
| 会话标题 | 第一轮后用一次辅助请求（`max_tokens` 128）生成标题，并发出 `session_info_update` | 用作对话的默认标题，工程师改名后以 Studio 为准 |
| 工具结果 | MCP 文字结果连同外壳送给模型：`{"content":[…],"isError":false,"name":"lookup","server":"studio"}`；名单外工具返回 ``tool `X` is not available in this session`` | 6000 token 上限按送给模型的文字计算 |
| MCP 图片 | 结果里的图片以文字块加图片块送到模型，下一次请求带 1 张图 | 原件、出图结果、生成页直接以图片返回；模型不能读图时不提供这类工具 |
| 内存 | 单进程空闲 28.6 MB 工作集 / 6.6 MB 私有，跑完一轮 34.6 / 7.8 MB；4 个进程空闲 114.2 / 26.3 MB，跑完一轮 137.7 / 30.4 MB | 主 Agent 加默认 3 个子 Agent 约 140 MB；上限 8 个子 Agent 时 9 个进程约 310 MB |
| 会话配置 | `session/new` 返回 `permissions`（`acceptEdits`、`bypassPermissions`、`default`、`dontAsk`、`plan`、`auto`）、`model`（文本）、`context_prune`（`off`、`conservative` 等） | 换模型用 `session/set_config_option` 改 `model`；`permissions` 保持 `default` |
| 密钥 | 未在真实提供方上测。源码（`rebon-config` 的 `resolve_api_key`）只识别 `$OAUTH:` 前缀，其余值原样当密钥；`api_key_env` 只用于内置提供方预设，`apiKey` 里的 `${VAR}` 不展开 | 设置里保存的密钥原样写进 `<对话目录>/conversations/<对话>/agents/<Agent>/config/config.json`，每次启动进程时按当前设置重写 |

启动配置清单：

- 环境变量：`REBON_CONFIG_DIR=<对话目录>/conversations/<对话>/agents/<Agent>/config/`、`REBON_ALLOW_TOOLS`（只列 Studio 工具）、`REBON_DISABLE_AUTO_MEMORY=1`、`REBON_MODEL_TABLE_URL`（本机空端口）、`NO_PROXY` 含本机。
- config.json：`subAgentsEnabled:false`、`claudeCodexFallbackEnabled:false`、`updates.disabled:true`、工作目录的信任项；每个模型写明 `contextWindow` 和 `maxOutputTokens`。
- `REBON.md`：工作说明。
- `mcpServers`：只挂 Studio 的 HTTP 端点，路径和令牌按 Agent 区分。

## 文档与代码不一致的地方

- 官方 `PRIVACY.md` 写 `update.disabled`，代码读的是 `updates.disabled`（复数）。
- `claudeCodexFallbackEnabled` 缺省时会被写成 `true`，必须显式写 `false`。
- 信任检查看的是进程工作目录，不是 `session/new` 里的 `cwd`。
- 配置目录会持续写入会话 JSONL、file-history、提供方迁移结果和缓存，需要按会话清理或限额。

## 打包形态

安装包只带 Release 压缩包里的 `rebon.exe` 和 3 个许可文件（`scripts/stage_sidecars.mjs` 按 `scripts/sidecars.json` 的摘要核对压缩包和 exe 后放入）。阶段 0 时把暂存出的 `rebon.exe` 单独复制到一个空目录跑过当时的 `agent_live`：白名单查询执行、子 Agent 被拒、建议登记，全部通过。对话的界面实测用的也是这个 exe。Release 只构建 `rebon-cli`；上游 npm payload 里的其他 exe、compose-runtime、marketplace 不在压缩包里，也不是这条路径的依赖。

## 未测

| 项目 | 影响 |
|---|---|
| 真实模型读 MCP 图片 | 本地模拟提供方确认图片块送进了请求；真实模型能否认出内容取决于所选模型是否支持图片输入。本机没有视觉模型，阶段 7 也没测，见[对话派活验收](agent-chat.md) |
| 真实提供方上的密钥写法 | 按源码写字面密钥；接上真实接口后先确认一轮能通过认证 |
| pktmon 或防火墙出站拦截复测 | 网络结论目前基于代理日志和约 1.5 s 间隔的连接采样，短连接可能漏采 |
