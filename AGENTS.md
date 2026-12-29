# SOP Studio 开发约定

SOP Studio 是通用的工业作业指导书（SOP）编制应用：工程师和内置 Agent 对话，Agent 从受控 STEP、BOM 和工艺路线（可以只有工序名）做出可在 Excel 里自由编辑的作业指导书；文件交回后做差异、复审和署名。

## 硬性规则

1. **程序里没有机型。** 仓库用到的两款产品只是开发样本：一款用于开发，另一款在程序冻结后导入，只许补数据。代码、测试和文档不出现机型号，`pnpm check:literals` 在 CI 中扫描。
2. **生成与复审是两套代码。** 复审器从最终 XLSX 和受控输入重新计算，不读取生成器的中间结果或清单。
3. **几何用精确 B-Rep。** 孔轴、配合面、遮挡和拾取都交给 SolidCraft，不从显示网格或位图反推。
4. **Agent 是主角，签署只归工程师。** 工程师用对话派活，内置 Agent 自己读资料、决定做什么和先后顺序。它只通过应用自带的 MCP 工具操作项目：工具只在缺数据时拒绝，并说明缺什么；Studio 的检查报问题，不替 Agent 排步骤。写入的内容都是带执行者和出处的草稿，带草稿标识的页面不能签署；确认、署名、放行和写入公司库没有对应的 Agent 工具。Agent 内置在应用里，以 ACP 子进程运行，不开终端，不读写工具以外的文件，名单外的工具请求一律拒绝，子 Agent 同样受限。页面和修订的状态由 Studio 从项目数据判定，不凭 Agent 自报。新能力先做成 Agent 能用的工具。见 [对话派活](docs/agent-chat.md)。
5. **引擎版本钉死。** SolidCraft 和 Rebon 的版本、发行件与 SHA-256 记录在 `scripts/sidecars.json`，打包只用核对通过的文件。
6. **许可。** 不引入 GPL、LGPL、AGPL 依赖，包括 OpenCASCADE、FreeCAD、CadQuery。
7. **无 Python，无登录。** 存储用 SQLite 加不可变文件；修订文件写入后不再修改，署名绑定修订号与文件摘要。
8. **放行门禁。** 存在未处理的冲突、待确认项，或关键工位缺少署名时，放行接口返回 HTTP 409。
9. **真实资料不进仓库。** 受控原件、BOM、STEP 和人名只在本机。本地样本放 `apps/web/fixtures/`（已忽略），或用环境变量 `SOP_FIXTURE_DIR` 指向其他目录。
10. **界面不加解释性文字。** 不写说明段落、提示气泡、装饰性编号；状态和错误用语义元素直接表达。
11. **契约只有一处定义。** 数据类型在 `crates/sop-model` 定义，`apps/web/src/model` 由 `cargo test` 生成，不手改。字段含义写在 Rust 类型的文档注释里。
12. **注释从简。** 只解释非显然的算法或正确性约束。

## 目录

| 路径 | 内容 |
|---|---|
| `crates/sop-model` | 数据契约：公司库、产品项目、页面、视图、状态、修订与署名 |
| `apps/web` | 界面：左侧 Agent 对话，右侧画布分「工作簿」（工序页按真实工作表显示）和「项目设置」（资料、生成与复审、模型与设置；版式草稿也在这里打开）；组件用 shadcn/ui，规范见 `DESIGN.md` |
| `apps/desktop-tauri` | Tauri v2 桌面外壳，承载 `apps/web` |
| `skills/` | 给外部 Agent（Claude Code、Codex、WorkBuddy）用命令行的技能，随安装包附带；内置 Agent 的技能在 `crates/sop-server/guides` |
| `scripts/` | 机型字面量扫描、引擎二进制打包 |
| `docs/verification/` | 引擎实测与验收记录 |

## 命令

```powershell
cargo test --workspace                     # 契约测试，并重新生成 apps/web/src/model
cargo test -p sop-model --test fixtures -- --ignored   # 校验本地样本
pnpm install
pnpm --filter @sop-studio/web dev          # http://127.0.0.1:5179
pnpm typecheck; pnpm test; pnpm build
pnpm check:literals
```

提交前跑与改动相关的检查；改了 Rust 类型要连同生成的 TypeScript 一起提交。
