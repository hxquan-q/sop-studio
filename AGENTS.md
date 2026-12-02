# SOP Studio 开发约定

SOP Studio 是通用的工业作业指导书（SOP）编制应用：导入受控 STEP、BOM 和工艺路线（可以只有工序名），生成可在 Excel 里自由编辑的作业指导书；文件交回后做差异、复审和署名。

## 硬性规则

1. **程序里没有机型。** 仓库用到的两款产品只是开发样本：一款用于开发，另一款在程序冻结后导入，只许补数据。代码、测试和文档不出现机型号，`pnpm check:literals` 在 CI 中扫描。
2. **生成与复审是两套代码。** 复审器从最终 XLSX 和受控输入重新计算，不读取生成器的中间结果或清单。
3. **几何用精确 B-Rep。** 孔轴、配合面、遮挡和拾取都交给 SolidCraft，不从显示网格或位图反推。
4. **Agent 只提建议。** Rebon 以 ACP 子进程运行，只挂应用自带的白名单 MCP 工具，不开 shell、不写文件。每条建议带出处，可以被拒绝。单工序切片少于 6000 token，不读整份 BOM 或整棵 STEP 树。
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
| `apps/web` | 界面：项目、工序编审、签审三页 |
| `apps/desktop-tauri` | Tauri v2 桌面外壳，承载 `apps/web` |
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
