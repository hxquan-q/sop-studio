# SOP Studio

把受控 STEP、生产 BOM 和工艺路线变成作业指导书。路线可以只有工序名：用料和视图由程序从 BOM 与装配结构推出，推不出的由工程师在图上圈选。生成的 XLSX 在 Excel 里自由编辑，交回后程序原样存为新修订，列出差异、重新复审，再由工程师署名。

## 谁负责什么

| 角色 | 负责 |
|---|---|
| Harness（Rust） | 工序切片、生成 XLSX、独立复审、修订与署名 |
| SolidCraft | 精确 B-Rep 几何：实例结构、孔轴、拾取、出图 |
| Rebon | 在单道工序的事实范围内提建议，每条带出处、可拒绝 |
| 工程师 | 圈选、确认、在 Excel 里修改、署名 |

断开模型时，导入、生成、Excel 回收、复审和署名照常可用。

## 数据怎么放

- **公司通用库**：版式、规范、工具、标准步骤句、标准件、耗材。
- **产品项目**：路线、每道工序的用料、视图、坐标基准。参数一律记成名称、值、单位和出处。
- **修订**：每次生成或 Excel 交回都是一个不可变文件；SQLite 记录修订、差异、复审结论和署名。署名绑定修订号与文件摘要，文件一变签名即失效。

无需登录，也不依赖 Python。

## 开发

需要 Rust 1.99.1（`rust-toolchain.toml` 自动选用）、Node 22 以上和 pnpm。

```powershell
pnpm install
pnpm --filter @sop-studio/web dev        # http://127.0.0.1:5179
cargo test --workspace
pnpm typecheck; pnpm test; pnpm build
```

本地样本放 `apps/web/fixtures/`，或设 `SOP_FIXTURE_DIR` 指向其他目录。样本含受控资料，已被 `.gitignore` 排除。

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
| 2 一本做完 | 从 STEP、BOM 和薄路线起步做完整本，记录自动完成量和人工补充量 |
| 3 换一款 | 程序冻结后导入另一款产品，只补数据；必须改程序的地方记为通用性缺陷 |

开发约定见 [AGENTS.md](AGENTS.md)，引擎实测记录见 [docs/verification](docs/verification)。
