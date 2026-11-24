# SOP Studio

从 3D 模型（.stp）、工艺路线和生产 BOM 生成工位级作业指导书（SOP）：解析 → 逐工序智能体撰写 → 工程师审核签署 → 导出 xlsx。同一套前端代码支持浏览器与 Tauri v2 离线桌面两种运行方式。

## 组成

| 目录 | 作用 |
| --- | --- |
| `apps/web` | React 19 工作台：导入、工作台（5 视图 + 工步助手）、审核、工艺图、资产 |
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

更细的架构约束见 `AGENTS.md` 与 `specs/`。
