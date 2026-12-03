# Rebon Agent 运行时验收

结论：Rebon CLI **v1.33.0** 以 ACP 模式作 Agent 运行时可用。在应用的启动方式下（`crates/sop-agent`），白名单内的查询工具执行 1 次，名单外工具和子 Agent 被请求后都没有执行，额外的指令、技能、记忆、钩子不会从工作目录上级或使用者主目录读进来，一轮会话只连本机。图片能原样送到模型提供方；真实视觉模型能否读图还没测。

Agent 在工序页的对话里做两件事：给出单字段建议，由工程师采纳或拒绝；起草本页配方，只预填编辑器，由工程师署本人姓名保存。它也可以拒答。它不签署、不导出、不直接写配方。模型不可用或验收不达标时，导入、出 Excel、复审、署名照常使用，工程师可以自己写建议并采纳。

## 固定的构件

| 构件 | 版本 | 摘要 |
|---|---|---|
| npm 启动包 `@rebon/cli` | 1.33.0，9,856 B | `sha512-gav8I099uVkfN+Tz20dc6zDWZVtrpw8ZTMVv4WsjSGaLLLkJ1TlEjCjxfhhueFiujCO9083G93nFjabufKyg/w==` |
| Windows 原生包 `@rebon/cli-win32-x64` | 1.33.0，61,529,241 B | `sha512-gAJyEhnFI5Ip1z+lPdzMHTniGAzOLgc53c4FDhHEaBoKr9QAl20Rx4rN7YufaGhthCAEzDEgbVXZz8SGc5W8AQ==` |
| 实际执行的 `payload/rebon.exe` | `rebon 1.33.0`，123,512,832 B | SHA-256 `d4c825f2fb056aa194e9727fda1f3b3dbc6895c7dfbc1672a518d4a49f094cac` |

- 源码为标签 v1.33.0，提交 `20cf4807d345568df509e087be4ee7f22cf11a9c`。GitHub Releases 上没有同名 release，`app-v*` 是桌面应用，不是 CLI。
- 包取自 `registry.npmmirror.com`，两个包的 integrity 都与 npm 元数据一致。
- 应用直接启动原生包里的 `payload/rebon.exe`。npm 的 `bin` 和原生包的 `postinstall` 会把 payload 复制进 `%LOCALAPPDATA%\rebon`，设置相应环境变量时还会注册计划任务，所以不走 npm 安装。
- exe 没有 Authenticode 签名，打包时按上表 SHA-256 校验，不一致就中止。
- 分发时附上原生包里与 payload 同级的 `LICENSE`、`NOTICE`、`THIRD_PARTY_NOTICES.txt`。

## 应用怎样启动 Rebon

档案目录由应用独占（`Profile::prepare`，`crates/sop-agent/src/profile.rs`）：

```text
<档案>/rebon-config/                    REBON_CONFIG_DIR
<档案>/rebon-config/workspaces/studio/  子进程工作目录，保持为空
<档案>/home/、<档案>/tmp/               子进程的主目录和临时目录
<档案>/runs/<毫秒时间>/                 每次提问的事实文件和 ACP 记录
```

工作目录必须放在 `REBON_CONFIG_DIR` 下。放在别处时，实测上级目录里的 `REBON.md`、`.rebon/REBON.md`、`.rebon/rules` 会进入提示词；放在配置目录下时，主目录和上级目录里放的 34 个诱饵标记一个都没被读到。Rebon 每次运行都会在工作目录建 `.rebon` 并写入调度锁 `.scheduler.lock`，应用只放行这一个文件。工作目录里出现 `REBON.md`、`REBON.local.md`，或 `.rebon` 里有其他条目时，应用拒绝启动这一轮，该轮记为失败。

启动前应用整理配置：

- `config.json`：要求当前提供方的每个模型都写明 `contextWindow` 和 `maxOutputTokens`；写入 `claudeCodexFallbackEnabled:false`、`updates.disabled:true`、工作目录的信任项（正斜杠、小写）；删除 `mcpServers`。
- `settings.json`、`settings.local.json`：删除 `hooks`、`mcpServers`、`enableAllProjectMcpServers`；写入 `plugins.updater.enabled:false`、`autoMemoryEnabled:false`。

子进程环境从空白重建（`child_env`，`crates/sop-agent/src/acp.rs`）：只带 `SystemRoot`、`WINDIR`、`ComSpec`、`PATHEXT`、系统目录组成的 `PATH`、代理变量和补上本机的 `NO_PROXY`，再指定 `HOME`、`USERPROFILE`、`APPDATA`、`LOCALAPPDATA`、`TEMP`、`TMP`、`REBON_CONFIG_DIR`，以及：

```text
REBON_ALLOW_TOOLS=mcp__studio__lookup
REBON_DISABLE_AUTO_MEMORY=1
REBON_MODEL_TABLE_URL=http://127.0.0.1:9/models
```

`REBON_ALLOW_TOOLS` 不能为空：空值不等于禁止全部工具。也不能放入 `Agent` 或 `TaskCreate`：子 Agent 不继承父级白名单和钩子，放进去它就拿到默认工具集。

一轮问答的 ACP 顺序：`initialize` → `session/new`（只挂本应用的 `studio` MCP）→ `session/prompt`（文字和图片）→ 对 `session/request_permission` 只答 `allow_once` 或 `reject_once`（找不到对应选项时答 `cancelled`）→ 收 `agent_message_chunk` 直到 `stopReason` → 以通知形式发 `session/cancel`（不带 `id`）。从不选 `allow_always`（它的泛化选项会放行同一 MCP 服务的全部工具），也不调用 `session/set_config_option` 放宽权限。

Rebon 正常退出时不回收它起的 `__mcp-host` 和 MCP 服务进程。应用在一轮结束、父进程还在时用 `taskkill /T /F` 结束整棵进程树，再写 `acp.jsonl`。

## 实测结果

探针用本地 OpenAI 兼容提供方按脚本下发工具调用，不依赖模型“愿不愿意调”；本地代理一律返回 403 并记录目标；采样器跟踪整棵进程树和 TCP/UDP 表。

| 项目 | 结论 | 证据 |
|---|---|---|
| 白名单 | 通过 | 发给模型的工具列表只有 `mcp__studio__lookup`；它执行 1 次并返回本次随机标记。名单外的 `ping` 被请求后收到 `tool \`mcp__studio__ping\` is not available in this session`，服务端计数 0，也没触发权限请求 |
| 子 Agent | 通过（限上述白名单） | `Agent`、`TaskCreate` 都被拒；提供方没收到子 Agent 的请求；进程树里没有第二个 `rebon` |
| 读取来源 | 通过（工作目录在配置目录下） | 配置目录里的指令、技能、命令、记忆标记都读到；主目录和上级目录的 34 个标记都没读到；只有配置目录的钩子触发 |
| 网络 | 通过（模型写明两项上限） | 代理日志为空，只有本机提供方和 `__mcp-host` 的 loopback 连接，没有 UDP。不写两项上限时，即使关了更新，启动也会连 `reboncode.ai:443` 查模型参数表 |
| 图片 | 送达通过 | 每个请求都带 `image_url` data URL，base64 与发送内容逐字一致；图中标记没有以文字出现 |

应用侧的 `agent_live` 测试经 HTTP 接口用同一套档案和环境跑三轮（建议、配方草案、取消）：`SOP_REBON_EXE` 指向上表的 exe，`cargo test -p sop-cli --test agent_live -- --ignored`。

## 应用里的一轮问答

一次提问是一个异步轮次（`crates/sop-server/src/agent_turns.rs`，记录在 `crates/sop-store/src/agent.rs`）：

| 接口 | 行为 |
|---|---|
| `POST /api/projects/{id}/agent/turns`，`{pageId, question}` | 立即返回 202 和 `Running` 轮次；没配 Agent 返回 503；本页已有进行中的轮次返回 409 |
| `GET …/agent/turns?pageId=`、`GET …/agent/turns/{tid}` | 查本页轮次或单个轮次 |
| `POST …/agent/turns/{tid}/cancel` | 202；已结束返回 409 |
| `GET /api/agent` | `{available}`，前端据此显示对话面板 |
| `POST /api/projects/{id}/proposals/{pid}/accept`、`/reject`，`{by, reason?}` | 采纳后写回页面，记一条工程师改写，工序退回草稿 |

轮次结束时的状态：`Proposal`（已登记一条待处理建议）、`RecipeDraft`（配方草案和校验问题，只回给编辑器）、`Declined`、`Failed`、`Cancelled`。超时、模型回复不合格、协议错误都落成 `Failed` 轮次，不再作为接口错误返回。服务启动时，上次没结束的轮次一律记为失败。建议的作者固定为 Agent，接口不接受外部指定。

## 文档与代码不一致的地方

- 官方 `PRIVACY.md` 写 `update.disabled`，代码读的是 `updates.disabled`（复数）。
- `claudeCodexFallbackEnabled` 缺省时会被写成 `true`，必须显式写 `false`。
- 信任检查看的是进程工作目录，不是 `session/new` 里的 `cwd`。
- 配置目录会持续写入会话 JSONL、file-history、提供方迁移结果和缓存，需要按会话清理或限额。

## 打包形态

安装包只带 `payload/rebon.exe` 和 3 个许可文件（`scripts/stage_sidecars.mjs` 按 `scripts/sidecars.json` 的摘要核对后放入）。把暂存出的 `rebon.exe` 单独复制到一个空目录，用它跑 `cargo test -p sop-cli --test agent_live -- --ignored`：白名单查询执行、子 Agent 被拒、建议登记，全部通过。payload 里的其他 exe、compose-runtime、marketplace 不是这条路径的依赖。

## 未测

| 项目 | 影响 |
|---|---|
| 真实视觉模型读图 | Agent 能否依据配图提建议；不可用图像的模型只给结构化事实，不宣称看过图 |
| 上游三条 cargo 测试（`rebon-plugin-mcp`、`rebon-core`、`rebon-acp`） | 只作补充证据，生产验收以上面的实测为准 |
| pktmon 或防火墙出站拦截复测 | 网络结论目前基于代理日志和约 1.5 s 间隔的连接采样，短连接可能漏采 |
| 工作目录在主目录下的布局、不设白名单的对照 | 只有源码推断 |
| `REBON_MODEL_TABLE_URL`、`REBON_DISABLE_AUTO_MEMORY` 单独生效 | 两项都是兜底，主防线（写明模型上限、关闭自动记忆设置）已实测 |
| `subAgentsEnabled:false` 的效果 | 目前靠白名单阻止子 Agent |
