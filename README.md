# SOP Studio

把受控 STEP、生产 BOM 和工艺路线变成作业指导书。路线可以只有工序号和名称。工程师在对话里给内置 Agent 派活，Agent 读这些资料，匹配 BOM 与装配实例，起草各工序的分料、步骤和参数，出图并生成 XLSX，复审后停在签署前。工作簿可在 Excel 里自由编辑，交回后原样存为新修订，列出差异并重新复审，不改写工序配方。达到签署条件的修订才可署名。

## 谁负责什么

| 角色 | 负责 |
|---|---|
| Rebon（内置 Agent） | 主角：读资料、定步骤、起草、出图、生成、按复审返工；写入都是带出处的草稿 |
| Harness（Rust） | 给 Agent 的工具和检查：导入、工序切片、生成 XLSX、独立复审、修订与署名 |
| SolidCraft | 精确 B-Rep 几何：实例结构、孔轴、拾取、出图；只用几何能力，自带的 Agent 由 Rebon 替代 |
| 工程师 | 派活、回答 Agent 的提问、审阅草稿、在 Excel 里修改、署名 |

断开模型时，导入、生成、Excel 回收、复审和署名照常可用。

## 数据怎么放

- **项目文件夹**：项目就是本机的一个文件夹，路线、BOM、STEP 和成品 SOP 放进去即可，拖进 Studio 的文件也复制到这里。Studio 按内容识别各文件的用处，路线、BOM、STEP 各恰好一份时自动导入，然后等工程师派活；认不准的由 Agent 读文件后指认，读完仍分不清再问工程师，工程师也可以在资料页指认。生成的工作簿另存一份到文件夹的 `输出/`，不覆盖已有文件。
- **项目数据**：路线、每道工序的用料、视图、坐标基准，存在 Studio 的存储里，原件导入时归档一份。参数一律记成名称、值、单位和出处。
- **版式**：文件夹里的成品 SOP 对得上已抽取的版式时用那个版式，否则用内置的 A3 横版通用版式。版式从成品 SOP 抽取，或用 `sop import` 从导出目录导入。
- **修订**：每次生成或 Excel 交回都是一个不可变文件；SQLite 记录修订、差异、复审结论和署名。署名绑定修订号与文件摘要，文件一变签名即失效。

无需登录，也不依赖 Python。

## 开发

需要 Rust 1.99.1（`rust-toolchain.toml` 自动选用）、Node 22 以上和 pnpm。

```powershell
pnpm install
cargo test --workspace
pnpm typecheck; pnpm test; pnpm build
```

联调时在两个终端分别运行本机 API 和 Vite：

```powershell
cargo run -p sop-cli -- serve --store .local/store --solidcraft .\solidcraft-cli.exe
pnpm --filter @sop-studio/web dev        # http://127.0.0.1:5179
```

将 `.\solidcraft-cli.exe` 换成已安装的 SolidCraft CLI 路径。本地演示样本放 `apps/web/fixtures/`，或设 `SOP_FIXTURE_DIR` 指向其他目录，再打开 `http://127.0.0.1:5179/?demo=1`。受控样本不进仓库。

桌面版：

```powershell
pnpm --filter @sop-studio/web build
pnpm --filter @sop-studio/desktop-tauri tauri build
```

## 进度

| 阶段 | 验收 |
|---|---|
| 0 地基 | 引擎实测、三页样稿、数据契约 |
| 1 一页走通 | 导入 → 出 Excel → 复审拦住红样本 → Excel 交回 → 署名；Agent 提一条可拒绝的建议 |
| 2 对话派活 | 在 Studio 的对话框里一句话派活，内置 Agent 用 Studio 工具从导入做到复审，停在签署前；成品 SOP 一句话转成版式模板。见 [对话派活](docs/agent-chat.md) 与 [工作台布局和逐步验收](docs/agent-chat-ui.md) |
| 3 一本做完 | 补齐封面、目录、流程图等非工序页，从 STEP、BOM 和薄路线起步做完整本，记录自动完成量和人工补充量 |
| 4 换一款 | 程序冻结后导入另一款产品，只补数据；必须改程序的地方记为通用性缺陷 |

开发约定见 [AGENTS.md](AGENTS.md)，引擎实测记录见 [docs/verification](docs/verification)。
