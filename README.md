# SOP Studio

从 3D 模型（.stp）、工艺路线和生产 BOM 生成工位级作业指导书（SOP）：解析 → 逐工序智能体撰写 → 工程师审核签署 → 导出 xlsx。同一套前端代码支持浏览器与 Tauri v2 离线桌面两种运行方式。

## 新版草稿工作台

用 ZX-1149KM、ZX-1251KM 的受控基线核对工序，在助手里查询参数和检验要求，或提出标注重排。采纳提案后，可对照基线和新草稿，下载含可编辑标注的单页 XLSX。

在 Studio 仓库根目录构建并启动（`D:\stp` 为已按[主仓开发指南](../docs/development.md)初始化、备齐两机型渲染缓存的 Harness 仓库）：

```powershell
pnpm -C apps/web exec vite build --config vite.studio-next.config.ts
cargo run --locked --manifest-path crates/studio-core/Cargo.toml -- D:\stp
```

打开 <http://127.0.0.1:3792>，选择 `ZX-1149KM / A05`。点「重排当前工序标注」，确认变更范围后点「采纳重排」，再下载工序草稿。重排只移动标注框，沿用原图、零件锚点、标注文字和工艺值。

草稿默认保存在 Harness 仓库的 `.scratch/studio-next/default/`。Harness 输入更新后，在启动命令末尾加一个新工作区名（例如 `december-build`），旧草稿仍保留。原工作区、审批和已发布文档仍由现有 Studio 管理。新版目前没有整本发布、CAD 重出图或模型接入。

## 组成

| 目录 | 作用 |
| --- | --- |
| `apps/web` | React 19 工作台：导入、工步工作台、独立对话页、审核、工艺图、资产、设置 |
| `crates/studio-core` | 新版工作台本机服务：受控资料索引、工序证据、提案和草稿修订 |
| `apps/desktop-tauri` | Tauri v2 桌面壳，随机端口拉起 `sop-orchestrator` sidecar 并注入一次性 token |
| `services/orchestrator` | 本地 HTTP 服务：导入流水线、工步生成、逐工序对话、签署、导出 |
| `services/sop-compiler` | `sop_cli`，按模板渲染 SOP xlsx 并回填图片 |
| `crates/solidcraft-sop-bridge` | 3D 求值/渲染桥，为每个工序输出视图图 |

## 开发

```powershell
pnpm install
pnpm -r typecheck
pnpm -r test
pnpm -C apps/web dev          # 浏览器模式，编译器走 uv
```

## 打包

```powershell
node scripts/stage_sidecars.mjs                 # 生成 solidcraft-cli / sop-orchestrator / sop-cli
pnpm -C apps/web build                          # 产出 apps/web/dist
pnpm -C apps/desktop-tauri exec tauri build     # 产出安装包与免安装 exe
```

产物在 `apps/desktop-tauri/src-tauri/target/release/`：

- `sop-studio-desktop.exe`：免安装，直接运行（sidecar 就在同目录）
- `bundle/nsis/*.exe`、`bundle/msi/*.msi`：安装包

## 运行前提

工步生成与对话复用本机 pi 的模型配置（`~/.pi/agent` 下的 `models.json` / `settings.json` / `auth.json`），默认取其中的默认模型。配置或模型服务不可用时，接口返回 `AGENT_UNAVAILABLE`，界面提示检查模型与认证配置。

「设置」页会列出本机已安装的全部提供方与模型，可把某个模型保存为 SOP Studio 的应用级默认模型（写入应用数据目录的 `settings.json`，不改 `~/.pi/agent/settings.json`），并可直接测试一次真实调用。未设置、模型不存在或该提供方未认证时，回退到 Pi 全局默认模型。

工步生成与逐工序对话通过 SSE 推送增量文本，界面逐字显示；生成过程中客户端断开不会中止后台任务，对话中断则不写入半截回复。独立的「对话」页按工步保存会话，切换工步不会串台，助手给出的修改稿仍会先过 G1–G4 校验，再由工程师决定是否套用。

更细的架构约束见 `AGENTS.md` 与 `specs/`。
