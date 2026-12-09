# SolidCraft 几何引擎选版

结论：应用固定使用 SolidCraft **v0.53.0 独立 CLI**，以常驻的无界面 MCP 会话出图。整机会话里的出图、遮挡下的拾取、重复实例和三层嵌套实例都已实测，整机局部图的正反两面已经挂进工作簿。还没测的是 GLB 实例名、roll 不为 0 的相机和深层生产装配的局部出图（见“未测”）。v0.44.1 留作兼容基线，v0.43.0 没有 `view.pick`，不再使用。

## 固定的构件

| 版本 | 用途 | 下载包 | 包 SHA-256 | `solidcraft-cli.exe` SHA-256 |
|---|---|---|---|---|
| 0.53.0 | 应用使用 | [solidcraft-cli-0.53.0-windows-x64.zip](https://github.com/bherbruck/solidcraft/releases/download/v0.53.0/solidcraft-cli-0.53.0-windows-x64.zip)，104,512,747 B | `52aa55c6ddb73165c4e73c90b24d15511aeacf904657d7cf9513572bade18efa` | `517fce8c7ee2daf2cac5f5ca44a251553f030282ef65e6fd843417e1ab968315`，326,466,048 B |
| 0.44.1 | 兼容基线 | portable 包，178,343,067 B | 与官方 SHA256SUMS 一致 | `1e364d12c66f21e3749e835507b08e9d6b62082e26575e9b9e3815f0d4d8b13a` |

两个下载包都与官方 `SHA256SUMS` 核对一致。打包时校验 exe 的 SHA-256，不一致就中止。Studio 里旧的 vendor 副本和本机装的 0.43.0 都不作为来源。

## 已实测的结果

**单件拾取。** 对单件密封圈 STEP 竖直打两条射线：穿过环料的一条命中密封圈实体，深度 91.45 mm，法向 (0,0,1)；穿过中心孔的一条返回 `null`。0.53.0 和 0.44.1 输出逐字相同，0.43.0 报 `unknown command \`view.pick\``。

**整机加载（eval）。**

| | 0.53.0 | 0.44.1 |
|---|---|---|
| 墙钟 | 989 s | 约 583 s |
| 峰值内存 | 约 3.3 GB | 约 4.0 GB |
| body | 1140 | 1140 |
| 面 / 边 | 63,210 / 139,057 | 55,603 / 123,399 |

两次是串行跑的，0.53.0 在前，冷热缓存条件不同，耗时不能用来比较两版。面数和边数不同说明两版的导入缝合结果不一样：**面编号不能跨版本使用**。body 的 `closed` 字段在两版间从 547 个 `false` 变成 0 个，**不能用它判断物理实例或用量**。

**装配查询、显隐、出图。** 用单件文件（本身就是“装配 → 1 个实例”）实测：

- `component.list` 给出每个组件的 `occurrences[{id, name, component, parent, transform 4×4}]` 和 `bodies`，按 `parent` 链可拼出实例路径。实例名形如 `零件名:序号`。
- `occurrence.properties` 给出单个实例的世界坐标包围盒和质心；0.53.0 另有 `placement.world/in_parent`，0.44.1 为 `null`。嵌套实例要传 `path`。
- `assembly.bom` 只按料号汇总数量，没有实例路径。
- `browser.visibility` 隐藏实体后，同一条射线穿过它返回 `null`。
- `snapshot` 无界面出图，渲染器为 `gpu`；单件冷出图 0.53.0 用 2.2 s（含加载）。

整机中重复实例的 body 名带装配路径后缀，如 `名称 (根:1/名称:2)`，第一个实例没有后缀。

**STEP 文件必须带扩展名。** `run --in` 遇到没有 `.step`/`.stp` 扩展名的文件，会当作设计 JSON 读，报 `expected value at line 1 column 1`；MCP `open` 也一样，同一文件改名为 `*.step` 后能打开。存储里的归档原件没有扩展名，应用打开前一律经 `sop_ingest::SolidCraftStep::prepare` 处理：标准扩展名原路传入，其余复制成临时 `*.step`，会话结束前不删。

## 整机会话实测

2026-12-03 在本机用 0.53.0（commit `3e72c48`）的 `mcp --headless --structured` 会话实测整机 STEP，出图 1200×900，渲染器 `gpu`。

**打开模型要 16–36 分钟，每次差别很大。**

| 测量 | 耗时 |
|---|---|
| CLI `run` 加载并 eval | 989 s |
| 出图会话：冷开加正反两面局部图 | 966 s |
| MCP `open` STEP | 1,416 s |
| MCP `open` STEP，另起进程 | 2,134 s |
| MCP `open` 自存的 `.sc`，另起进程 | 1,582 s |

CLI 单次 `run` 只解析加网格时要 280–306 s，比 MCP `open` 快得多，原因没查。`.sc` 缓存帮不上忙：会话内 `save` 返回 `cache_not_saved`（导入的零件还在检查）；CLI 能存出 14.25 MB 的 `.sc`，但重新打开时解析只要 0.27 s、重算却要 464 s，加网格后比直接读 STEP 还慢。所以应用只打开一次，让会话常驻。

**模型打开后，一张图几秒出完。**

| 步骤 | 耗时 |
|---|---|
| `render.camera.fit`，第一次 | 20.2 s |
| 整机图，第一张 | 11.8 s |
| 整机图，同相机第二张 | 3.9 s，与第一张逐字节相同 |
| 隔离 3 个实例 | 0.7 s |
| 隔离后出局部图 | 0.07 s |
| 着色、取消隔离 | 各不到 0.1 s |
| `view.pick`，第一次 | 28.0 s |
| `view.pick`，之后每次 | 1.8–3.3 s |

第一次取景和第一次拾取明显慢，像是在建加速结构；之后都在秒级。

**拾取分得清重复实例和嵌套实例，并按远近返回。**

- 三条斜射线只取最近命中时，都先打在上方壳体 `[2,4]` 的顶面：z = 44.80，法向 (0,0,1)，深度 211.8–214.3 mm。
- 加 `all: true` 后按深度列出全部命中。第一条依次是 `[2,4]`、`[2,6]`、`[2,16,18]`、`[2,16,20]`、`[2,16,22]`、`[2,301]`、`[2,646]`；第二条穿过同一零件的另一个实例，返回 `[2,7]`、`[2,23,18]`、`[2,23,20]`、`[2,23,22]`、`[2,647]`。重复实例和三层路径都能分开。
- 从环心竖直往下打：先命中壳体 `[2,4]`（z = 44.8），再命中下方的嵌套实例 `[2,16,22]`（z = 17.15）。
- 在整机上对第二层实例 `2/1052` 出正反两面局部图，两面的标注都落在可见表面上，没有拾取 finding；重出其中一面后，另一面的图和标注不变。

**着色按零件定义生效。** `appearance.assign` 按组件名着色。只指定一个实例时返回 `components:[5]`，截图里同一零件的两个实例都变了色。局部图靠隔离只留焦点件和上下文件，看不出影响；整机图里同名零件会全部高亮。

**斜视图的投影公式成立。** yaw 0.6、pitch 0.55、1200×900 的局部图里，两个零件轮廓中心在 (382, 527.5) 和 (817, 371.5)，按下文公式算出 (382.4, 527.8) 和 (817.6, 372.2)，差不到 1 px；比例尺 7.9759 px/mm。`camera.rs` 的 `projection_matches_solidcraft_probe` 把这组相机和像素值固定为回归用例。

## 调用约定

应用用常驻会话：

```text
solidcraft-cli mcp --headless --structured --all-tools --allow-path <模型目录> --allow-path <出图目录>
```

stdio 上走 JSON-RPC：先 `initialize`，再调工具 `version`、`open`；之后的命令经工具 `call_command` 以 `{"id":"<命令>","params":{…}}` 发出，截图用工具 `screenshot`。`isError: true` 视为失败。

批处理和单张出图仍可用于排查：

```text
solidcraft-cli run <script.json> --in <文件.step> --results --json-out <out.json>
```

`script.json` 的格式是 `{"commands":[{"command":"<id>","params":{…}}]}`。每步结果依序写入 JSON 数组；成功退出码 0，失败退出码 1，stderr 为 `error: step N (<命令>): …`。

```text
solidcraft-cli snapshot --in <文件> --out <png> --width W --height H \
  --camera '{"target":[x,y,z],"yaw":弧度,"pitch":弧度,"distance":mm[,"fov":弧度]}' \
  --no-grid --no-axes [--body 名称:color=#rrggbb] [--body 名称:opacity=0.3]
```

`--body` 只改外观，不能当实体身份用；实体身份只认 `view.pick` 返回的 `occurrence`、`occurrence_name`、`body` 和 `component.list` 的实例树。

## 应用怎样出图

**会话。** 服务只开一个会话，按 STEP 的 SHA-256 复用，同一时间只出一张图。模型换了，先关掉旧会话再打开新的，整机模型占内存很大。超时：初始化 60 s，打开 2 h，单步 10 min。任一步超时，或出图后显示状态没能恢复，会话标为中断，下一张图重新打开模型。

**不把图挂到换过的模型上。** 出图开始时记下 STEP 摘要；每张图挂到页上前，在存储锁内重查当前 STEP，摘要不同或已没有当前导入，就以“模型已被替换，请重新出图”结束作业，不挂图。

**构图。** 局部图隔离焦点件和上下文件，用两者包围盒的并集取景，零件占画面 6/11，两侧留给标注；默认 yaw 0.6、pitch 0.55。整机图用 `render.camera.fit`。背面图把相机转到对侧（yaw 加 π、pitch 取反），双面请求拆成正面和背面两次出图，分占相邻两个图位。焦点件用 `#E8590C` 着色。

**出图尺寸。** 按面板 EMU 尺寸、96 dpi 的两倍出图（每像素 9525 EMU），长边不超过 4096 px，短边不小于 16 px。发布前检查 [PNG 块结构和 CRC](https://www.w3.org/TR/png-3/#chunk-layout)：截图截断、数据块损坏或缺少结束块时不会生成配图草稿，也不会嵌入工作簿。不对像素重编码。

**恢复显示。** 出图后逐项撤回本次改动：取消隔离、重新显示隐藏的实例、清除着色。撤回失败时会话标为中断。

**重试只使用本次截图。** 每次截图写到当前出图目录下的新临时子目录。即使旧内核写完 PNG 才退出，下一次委托也读不到旧文件；内核回执成功但没写出本次 PNG 时不挂图，工程师可以核对图位后显式重试。

**锚点。** 每个焦点件沿视线发 25 条射线（中心一条，加上八个方向各三圈，圈半径为零件投影半宽高的 0.35、0.7、0.92），一次请求最多 1024 条，所以一张图最多 40 个焦点件。请求带 `all: true`，应用按当前显隐自行过滤：跳过隐藏的实例和隔离范围外的实例，取第一个可见命中，且它必须属于该焦点件。

- 命中：锚点用命中点，来源记为“SolidCraft {版本} 视线拾取命中可见表面”。
- 25 条都被挡或落空：锚点退回包围盒中心，并给出待核项“焦点件被遮挡或未命中，请核对标注位置”。

## 锚点投影

CLI 没有三维点到像素的投影命令，应用自己算。相机位置：

```text
eye = target + distance · (−sin yaw · cos pitch, −cos yaw · cos pitch, sin pitch)
```

Z 轴朝上。不给 `fov` 时是正交投影：图高对应 `0.8 · distance` mm，`target` 落在图像中心，比例尺为 `图高像素 ÷ (0.8 · distance)` px/mm。

用单件俯视图核对：800 px、distance 40 mm，理论 25 px/mm；实测环心 (399.5, 399.5)，外圈半径 168 px（理论 168.75），误差小于 1 px。斜视图的核对见上文“整机会话实测”。

## 许可与分发

- 本体 MIT OR Apache-2.0，几何内核 solidcore 为 Apache-2.0；第三方依赖均为宽松许可，含 GPL/LGPL 的只有可选择 MIT 或 Apache 的双许可项。
- 随应用分发时附上 `LICENSE-MIT`、`LICENSE-APACHE`、`NOTICE`、`THIRD-PARTY-LICENSES.txt`（也可用 `solidcraft-cli licences` 导出）。
- 名称、logo、图标受 `LICENSE-BRAND` 约束，不在上述授权内：产品不得用 SolidCraft 的名称或 logo 做品牌。

## Linux 合成样件复验

用官方 v0.53.0 Linux x86_64 CLI 在 Debian 13 复验。下载包 SHA-256 为 `7431509bd9d964dd952c09aed3409335933bad82e632e98ae2eccb96ff9a4ec4`；应用发布包仍固定使用上表的 Windows 构件。

- 单零件：用 SolidCraft 生成 `26 × 20 × 12 mm` 的合成方块 STEP。运行 `sop-render` 的 `renders_focus_with_anchored_callout`，正反面 PNG 和可见表面拾取通过。
- 重复件：用 [SolidCraft v0.53.0 的公开合成 STEP](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)，经同一 Renderer 在正反面出图。分别定位装配实例 `2/4`、`2/5`；两件都命中可见表面，产生各自标注，无渲染发现项。
- 本机 API：用上述 STEP 加合成 BOM、两道工序路线建立文件夹项目；三份资料正确识别并导入。走工程师接口为 `A01` 的第一图位出图，生成 XLSX 后重新读回，`A01` 有一张 PNG、`A02` 没有图片。此项验证的是原生引擎和成品落图，不替代 Agent 草稿、确认及签署门禁测试。
- Agent MCP：同一个合成模型通关 `render_targets`、按工序 BOM 选件和 `render`。用原生 CLI 命中两件的表面并生成标注，真实 PNG 只写入 `A02` 的第二个图位。带图位草稿的修订不能签署；撤回草稿还原工序页和项目视图，但不修改已生成的 XLSX。

可用 `SOLIDCRAFT_EXE` 指定 CLI 的绝对路径、`SOP_TEST_CYLINDER_TWICE` 指定上面 STEP 的绝对路径，重跑 `cargo test --locked -p sop-server --test agent_render native_repeat_fixture_reaches_downloadable_workbook -- --ignored --exact`。

该集成测试还覆盖服务重启后重新读取待确认配图、工程师确认并生成新修订：新工作簿保留同一张 PNG、移除草稿标识；旧修订字节不变。重复生成相同内容不新增修订。独立的未解决图位评论继续阻止签署。另有进程级回归验证同一项目出图未完成时，网页和 Agent 的生成接口都拒绝提前生成。

受控出图发布后，对话中的写入事件可以按项目、页面、图位和不可变图片路径对回实际图稿。MCP 成功生成工作簿时，工具结果事件另带归档修订号和文件 SHA-256；验收直接对下载的 XLSX 字节核对摘要。受阻调用和旧版文字结果没有归档凭证。

这组验证只覆盖小型合成件，不代表任意生产 STEP 的耗时、遮挡和视觉质量。

## 单实例工程白模

沿用 [SolidCraft v0.53.0](https://github.com/tangency-labs/solidcraft/releases/tag/v0.53.0)，不更换几何引擎或引入额外依赖。[DCC-MCP-FreeCAD 的 PNG 快照](https://github.com/dcc-mcp/dcc-mcp-freecad#headless-render-snapshots) 和 [AgentCAD 的零件隔离与四视图](https://github.com/jdilla1277/agentcad) 可作交互参考。前者的显隐参数面向顶层非容器对象，需要 FreeCAD GUI 和 Qt 离屏环境；Studio 已用 SolidCraft 验证嵌套装配实例路径，且工程约定不引入 FreeCAD/OCCT 依赖。`detailOccurrence`、`style`、`direction` 均为现有受控 `render` 的可选参数，不开放任意 CAD 命令、项目外文件或工程审批。

同一公开双圆柱夹具，BOM 分配两件；只为明确的嵌套路径 `2/5` 出图，`2/4` 不渲染。实际 Linux CLI 输出等轴测、正、俯、右和仰视 PNG（1632×648）。每张图只对 `2/5` 生成可见面锚点；俯视矩形轮廓、右视圆形轮廓与原件相符。右视 PNG 进入 `A02` 的第二图位 `O15:AD26`，并作为相同字节写进 Excel；修订仍是草稿。其他工序不变，原始 STEP 摘要不变。过期工序页、未证实或无分配的实例在启动引擎前被拒绝。

用上述环境变量重跑 `cargo test --locked -p sop-server --test agent_render native_white_model_presets_isolate_one_repeat_and_export_exact_slot -- --ignored --exact`。此验证不是任意截面剖切、生产大 STEP 或 Windows 桌面验收。

## 旧版生产 BOM 到 XLSX：一键原生验收

准备 Node、Rust、支持 headless 渲染的环境、上面固定版本的 CLI，以及同一个[公开双圆柱 STEP](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)：

```sh
node scripts/check-cad-workbook.mjs /path/to/solidcraft-cli /path/to/cylinder_twice.step
```

脚本核对 CLI 版本与两个样本的摘要，使用本地文件，不下载原件或引擎。合成 Excel 97 `.xls`（BIFF8）从同目录的 FODS 源表另存而来；源表只包含虚构资料，验收不需要安装 Office。打开文件夹时按内容认出生产 BOM；只导入生产物料页，不把封面、修订、PCBA 或调试物料混入。BOM 位号按原文保留；出图用工程师已分料工序中明确选定的装配实例，不按位号顺序推定对应关系。测试用真实 CLI 出图，沿 XLSX 工作表和绘图的关系查证图片位于正确工序页、正确图位，核对物料行、草稿标签、归档与下载摘要。

这一链路不验证从压缩包直接导入、参考文件的目录/维修流程/续页复刻，也不判断工艺变体是否兼容。表面处理等变体不能因修订号相同而视为可以互换，需工程师核对；不从 CAD 图推断工艺参数。

## 未测

| 项目 | 影响 | 已有线索 |
|---|---|---|
| 生产模型的深层嵌套实例出图 | 子装配里的零件能否单独隔离、取景和打锚点 | 两层合成重复件已复验；尚未用受控整机的深层实例复测 |
| MCP `open` 比 CLI `run` 慢的原因 | 首次出图要等多久 | CLI 解析加网格 280–306 s，MCP `open` 1,416–2,134 s |
| GLB 导出是否保留实例名和路径 | 以后做三维预览时能否按实例高亮 | 两版都有 `file.export {format:"glb"}`；应用目前不导出 GLB |
| roll 不为 0 的相机 | 以后需要倾斜构图时的锚点位置 | 应用的相机 roll 恒为 0，投影只验过这种情况 |

## 出图并发与下一轮

人工和 Agent 委托都在入队时锁定工序页版本，开始前再次检查 STEP、版式和页面，写入时由存储事务最后检查版本。页面改过就重新选件、对图位，不发布旧输出。正在执行的同图位委托不被新请求抢占；人工重出若会覆盖待确认的 Agent 图，先复核或撤回。邻近且不重叠的空图位仍可单独出图；同一页多次出图按顺序提交。双面委托只要有一面图位受阻，就不生成另一面。

待处理的可靠性事项，按优先级：

1. **作业跨重启身份。** 当前作业仅保存在进程内，序号可能被下次启动复用。改用不会重用的作业标识，旧对话卡明确显示“已中断/已过期”；终态历史按项目限量，不能清理进行中的作业。
2. **故障记录。** 在本机提供按作业号检索的详细日志与保留规则，不把路径和引擎原始输出传进 Agent 对话。

### 作业诊断与工作簿快照

失败的出图状态通过网页 REST 和项目内 MCP `render_status` 返回相同的失败代码和下一步提示。不回显内核 stderr、临时路径或归档错误原文。 工作簿仍在归档但未复制到项目目录时，Agent 只收到下载提示，不接收本地文件名和路径。原因区分用户取消、排队替代、图位/页面或 STEP 变化、引擎不可用/超时/拒绝以及本机存储故障。

生成 XLSX 时，将受控模板、版式、页面、图像和草稿标识的输入摘要与具体修订一同登记。签审接口对照这份输入快照：一致为 `current`，输入变了为 `stale`，旧档、Excel 回传或当前输入不可读为 `unknown`。快照不比较两个 XLSX 的单元格差异，也不推进审计、确认、署名或放行。相同 XLSX 可复用原修订；确认字节无误后，可登记最近一次成功生成所用的输入。

`render_targets` 的 `evidence` 只汇总已记入本工序分料的 BOM 行：`wholeCount` 是整机件数，`operationCount` 是本工序已分到的件数（非按件或缺值为 null）；图号/别名统计沿用可出图的几何候选。弱候选只用于核对，`contestedCount` 是这些几何候选中仍有其他 BOM 行以同级或更强证据认领的数目。被阻挡的行依然没有可选实例。就绪行有多个候选、且只想画一件时，`detailNeedsExplicitOccurrence` 提醒提供具体实例；不把整组出图当成选单件，也不按位号、库存或路径顺序推断归属。

公开双圆柱＋旧 XLS 验收里，BOM 的一行给两件，工程师的工序分料也显式输入两件，系统只报告两个图号候选。测试操作者指定 `2/5`、上视白模和 A02 的第二图位，最后解析 XLSX 验证同一 PNG。其他合成用例证明同名、数量不吻合和多行认领时只返回证据，仍拒绝有歧义的出图。
