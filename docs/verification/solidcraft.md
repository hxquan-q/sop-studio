# SolidCraft 几何引擎选版

应用按 [sidecars.json](../../scripts/sidecars.json) 固定 **SolidCraft v0.63.0 独立 CLI**，以常驻的无界面 MCP 会话出图。公开双圆柱样件中，实例 `2/4`、`2/5` 的名称分别为 `cylinder_twice`、`cylinder_twice (2)`，共用组件定义 `3`。选件、隔离与拾取仍按完整实例路径；着色和恢复按组件 ID，不再用可能重复的名称。下文旧版整机测量是历史记录，不代表新版整机复验。

## 固定的构件

| 版本 | 用途 | 下载包 | 包 SHA-256 | `solidcraft-cli.exe` SHA-256 |
|---|---|---|---|---|
| 0.63.0 | 应用使用 | [solidcraft-cli-0.63.0-windows-x64.zip](https://github.com/tangency-labs/solidcraft/releases/download/v0.63.0/solidcraft-cli-0.63.0-windows-x64.zip)，162,987,010 B | `0ecad9565a2a3657ffd69e42bbd298e16d33ccc1e83e64a04c0f049279d99f3e` | `b9786718070fda24c22312097d7d602f0fd846f8b18ae36e34cde2c31c352940`，469,937,152 B |
| 0.53.0 | 历史基线 | [solidcraft-cli-0.53.0-windows-x64.zip](https://github.com/bherbruck/solidcraft/releases/download/v0.53.0/solidcraft-cli-0.53.0-windows-x64.zip)，104,512,747 B | `52aa55c6ddb73165c4e73c90b24d15511aeacf904657d7cf9513572bade18efa` | `517fce8c7ee2daf2cac5f5ca44a251553f030282ef65e6fd843417e1ab968315`，326,466,048 B |
| 0.44.1 | 兼容基线 | portable 包，178,343,067 B | 与官方 SHA256SUMS 一致 | `1e364d12c66f21e3749e835507b08e9d6b62082e26575e9b9e3815f0d4d8b13a` |

0.63.0 下载包已与[官方 SHA256SUMS.txt](https://github.com/tangency-labs/solidcraft/releases/download/v0.63.0/SHA256SUMS.txt) 核对。打包时分别校验压缩包和 exe 的 SHA-256，不一致就中止。Studio 里旧的 vendor 副本和本机装的 0.43.0 都不作为来源。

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

**STEP 文件必须带扩展名。** `run --in` 遇到没有 `.step`/`.stp` 扩展名的文件，会当作设计 JSON 读，报 `expected value at line 1 column 1`；MCP `open` 也一样，同一文件改名为 `*.step` 后能打开。导入时标准扩展名原路传入，其余复制为临时 `*.step`。第一次出图打开模型时使用已核对摘要的临时 `.step` 副本，会话结束后清理。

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

**不把图挂到换过的模型上。** 每个出图作业用归档时保存的 SHA-256 核对实际文件；首次打开只读通过核对的独立 `.step` 副本，复用会话也重新检查原件，摘要不符以 `sourceMismatch`、读不到或复制不成以 `sourceUnavailable` 结束作业。若从备份误恢复了不同文件，先恢复原件再手动重试。各面出完、挂到页上前，在存储锁内重查当前导入的 STEP，摘要不同就以 `sourceChanged`、读不到当前 STEP 就以 `sourceUnavailable` 结束作业，不挂图。

**构图。** 局部图隔离焦点件和上下文件，用两者包围盒的并集取景，包围盒投影在画面宽、高两个方向上都不超过 0.76（`FILL_LOCAL`），余下留给标注；防错图和不带上下文件的局部图只按焦点件取景，比例为 0.84（`FILL_DETAIL`）。默认 yaw 0.52、pitch 0.78。整机图用 `render.camera.fit`。背面图把相机转到对侧（yaw 加 π、pitch 取反），双面请求拆成正面和背面两次出图，分占相邻两个图位。焦点件用 `#E8590C` 着色。

**出图尺寸。** 按面板 EMU 尺寸、96 dpi 的两倍出图（每像素 9525 EMU），长边不超过 4096 px，短边不小于 16 px。发布前检查 [PNG 块结构和 CRC](https://www.w3.org/TR/png-3/#chunk-layout)：截图截断、数据块损坏或缺少结束块时不会生成配图草稿，也不会嵌入工作簿。不对像素重编码。

**恢复显示。** 出图后逐项撤回本次改动：取消隔离、重新显示隐藏的实例、清除着色。撤回失败时会话标为中断。

**重试只使用本次截图。** 每次截图写到当前出图目录下的新临时子目录。即使旧内核写完 PNG 才退出，下一次委托也读不到旧文件；内核回执成功但没写出本次 PNG 时不挂图，工程师可以核对图位后显式重试。

**锚点。** 每个焦点件沿视线发 25 条射线（中心一条，加上八个方向各三圈，圈半径为零件投影半宽高的 0.35、0.7、0.92），一次请求最多 1024 条，焦点件超过 40 个时按整件分批请求。请求带 `all: true`，应用按当前显隐自行过滤：跳过隐藏的实例和隔离范围外的实例，取第一个可见命中，且它必须属于该焦点件。

Studio 的新标注按图位、归档 STEP 内容和请求的完整实例路径识别，与名字、选件顺序和拾取到的子件无关。新的模型归档不会借用旧模型的标注 ID；旧工作簿/评论中的序号型 ID 不迁移，也不会拿去指另一零件。

- 命中：锚点用命中点，来源记为“SolidCraft {版本} 视线拾取命中可见表面”。
- 25 条都被挡或落空：锚点退回包围盒中心，并给出待核项“焦点件被遮挡或未命中，请核对标注位置”。
- 图位放不下每件一个标注框时，同名焦点件（按标注文字或去掉实例序号的组件名）合成一个标注，文字后加“×件数”，指向组内命中件中标注 ID 最小的一件，与焦点顺序无关；每件的锚点照常保留。组内有件未命中时只给一条待核项，列出未命中的实例路径。

## 锚点投影

CLI 没有三维点到像素的投影命令，应用自己算。相机位置：

```text
eye = target + distance · (−sin yaw · cos pitch, −cos yaw · cos pitch, sin pitch)
```

Z 轴朝上。不给 `fov` 时是正交投影：图高对应 `0.8 · distance` mm，`target` 落在图像中心，比例尺为 `图高像素 ÷ (0.8 · distance)` px/mm。

用单件俯视图核对：800 px、distance 40 mm，理论 25 px/mm；实测环心 (399.5, 399.5)，外圈半径 168 px（理论 168.75），误差小于 1 px。斜视图的核对见上文“整机会话实测”。

## STEP 单位与嵌套实例

用 SolidCraft CLI 0.53.0 验收[公开双实例 STEP](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)的原始毫米、等价英寸及装配英寸/零件毫米三种表达。第二个实例的相机目标均为世界坐标 `[75, 0, 10] mm`，取景尺度、拾取坐标和工位引线一致。配方单位描述引擎输出，不表示源文件声明的单位。

另以合成子装配验证同一叶节点位于两个不同父路径时可以分别出图。旋转和平移后另一个实例仍按完整路径定位到正确世界坐标；关闭并重开模型后，同一图位的相机、锚点、引线和 PNG 一致。范围限这两份小样件，不推断所有混合单位或装配格式。

设置 `SOP_SOLIDCRAFT`（0.53.0 CLI）和 `SOP_PUBLIC_STEP`（上述公开 STEP），运行 `cargo test --locked -p sop-render --test native_step_units -- --ignored --test-threads=1`。

## 许可与分发

- 本体 MIT OR Apache-2.0，几何内核 solidcore 为 Apache-2.0；第三方依赖均为宽松许可，含 GPL/LGPL 的只有可选择 MIT 或 Apache 的双许可项。
- 随应用分发时附上 `LICENSE-MIT`、`LICENSE-APACHE`、`NOTICE`、`THIRD-PARTY-LICENSES.txt`（也可用 `solidcraft-cli licences` 导出）。
- 名称、logo、图标受 `LICENSE-BRAND` 约束，不在上述授权内：产品不得用 SolidCraft 的名称或 logo 做品牌。

## Linux 合成样件复验

用官方 v0.53.0 Linux x86_64 CLI 在 Debian 13 复验。下载包 SHA-256 为 `7431509bd9d964dd952c09aed3409335933bad82e632e98ae2eccb96ff9a4ec4`；应用发布包仍固定使用上表的 Windows 构件。

- 单零件：用 SolidCraft 生成 `26 × 20 × 12 mm` 的合成方块 STEP。运行 `sop-render` 的 `renders_focus_with_anchored_callout`，正反面 PNG 和可见表面拾取通过。
- 重复件：用 [SolidCraft v0.53.0 的公开合成 STEP](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)，经同一 Renderer 在正反面出图。分别定位装配实例 `2/4`、`2/5`；两件都命中可见表面，产生各自标注，无渲染发现项。
- 本机 API：用上述 STEP 加合成 BOM、两道工序路线建立文件夹项目；三份资料正确识别并导入。走工程师接口为 `A01` 的第一图位出图，生成 XLSX 后重新读回，`A01` 有一张 PNG、`A02` 没有图片。此项验证的是原生引擎和成品落图，不替代 Agent 草稿、确认及签署门禁测试。
- Agent MCP：同一个合成模型通关 `render_targets`、按本页物料的 STEP 候选选件和 `render`。用原生 CLI 命中两件的表面并生成标注，真实 PNG 只写入 `A02` 的第二个图位。带图位草稿的修订不能签署；撤回草稿还原工序页和项目视图，但不修改已生成的 XLSX。

可用 `SOLIDCRAFT_EXE` 指定 CLI 的绝对路径、`SOP_TEST_CYLINDER_TWICE` 指定上面 STEP 的绝对路径，重跑 `cargo test --locked -p sop-server --test agent_render native_repeat_fixture_reaches_downloadable_workbook -- --ignored --exact`。

该集成测试还覆盖服务重启后重新读取待确认配图、工程师确认并生成新修订：新工作簿保留同一张 PNG、移除草稿标识；旧修订字节不变。重复生成相同内容不新增修订。独立的未解决图位评论继续阻止签署。另有进程级回归验证同一项目出图未完成时，网页和 Agent 的生成接口都拒绝提前生成。

创建工作簿时，对 Studio 已归档的工序图用原内容地址校验读回的字节。即使替代文件是有效 PNG，也不能当作原图写进 XLSX；恢复原图或显式重新出图后才能生成。历史工作簿不改写，没有内容地址的旧配图不伪造归档摘要。

受控出图发布后，对话中的写入事件可以按项目、页面、图位和不可变图片路径对回实际图稿。MCP 成功生成工作簿时，工具结果事件另带归档修订号和文件 SHA-256；验收直接对下载的 XLSX 字节核对摘要。受阻调用和旧版文字结果没有归档凭证。

这组验证只覆盖小型合成件，不代表任意生产 STEP 的耗时、遮挡和视觉质量。

## 单实例工程白模

沿用 [SolidCraft v0.53.0](https://github.com/tangency-labs/solidcraft/releases/tag/v0.53.0)，不更换几何引擎或引入额外依赖。[DCC-MCP-FreeCAD 的 PNG 快照](https://github.com/dcc-mcp/dcc-mcp-freecad#headless-render-snapshots) 和 [AgentCAD 的零件隔离与四视图](https://github.com/jdilla1277/agentcad) 可作交互参考。前者的显隐参数面向顶层非容器对象，需要 FreeCAD GUI 和 Qt 离屏环境；Studio 已用 SolidCraft 验证嵌套装配实例路径，且工程约定不引入 FreeCAD/OCCT 依赖。`style`、`direction` 均为现有受控 `render` 的可选参数，不开放任意 CAD 命令、项目外文件或工程审批。

同一公开双圆柱夹具，BOM 分配两件；只为明确的嵌套路径 `2/5` 出图，`2/4` 不渲染。实际 Linux CLI 输出等轴测、正、俯、右和仰视 PNG（1632×648）。每张图只对 `2/5` 生成可见面锚点；俯视矩形轮廓、右视圆形轮廓与原件相符。右视 PNG 进入 `A02` 的第二图位 `O15:AD26`，并作为相同字节写进 Excel；修订仍是草稿。其他工序不变，原始 STEP 摘要不变。整机概览带白模或固定机位时在启动引擎前被拒绝。

用上述环境变量重跑 `cargo test --locked -p sop-server --test agent_render native_white_model_presets_isolate_one_repeat_and_export_exact_slot -- --ignored --exact`。此验证不是任意截面剖切、生产大 STEP 或 Windows 桌面验收。

## 旧版生产 BOM 到 XLSX：一键原生验收

准备 Node、Rust、支持 headless 渲染的环境、上面固定版本的 CLI，以及同一个[公开双圆柱 STEP](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)：

```sh
node scripts/check-cad-workbook.mjs /path/to/solidcraft-cli /path/to/cylinder_twice.step
```

脚本核对 CLI 版本与两个样本的摘要，使用本地文件，不下载原件或引擎。合成 Excel 97 `.xls`（BIFF8）从同目录的 FODS 源表另存而来；源表只包含虚构资料，验收不需要安装 Office。打开文件夹时按内容认出生产 BOM；生产物料页单独导入，PCBA、调试物料等其他物料表另行读出，不并入生产物料页，封面和修订页没有物料表头，不读。BOM 位号按原文保留；出图用工程师已分料工序中明确选定的装配实例，不按位号顺序推定对应关系。测试用真实 CLI 出图，沿 XLSX 工作表和绘图的关系查证图片位于正确工序页、正确图位，核对物料行、草稿标签、归档与下载摘要。

脚本还会运行[几何与试拍复验](agent-step-loopback.md#几何与试拍复验)，核对两个实例的世界坐标、圆柱轴、面间距和试拍机位在归档工作簿中的使用。

这一链路不验证从压缩包直接导入、参考文件的目录/维修流程/续页复刻，也不判断工艺变体是否兼容。表面处理等变体不能因修订号相同而视为可以互换，需工程师核对；不从 CAD 图推断工艺参数。

## 0.63.0 整机打开实测（Linux）

2026-12-15 在 128 核 Linux 服务器上用固定的 0.63.0 Linux 发行件测受控整机 STEP（千余个装配实例）。每项都在断网的新容器里从空的 `HOME` 开始，没有引擎导入缓存，也没有应用的实例树缓存。

| 测量 | 耗时 |
|---|---|
| headless MCP `open` | 118.9 s |
| 随后 `component.list` | 0.04 s |
| CLI `run` 只跑 `component.list` | 2,671 s |
| 同上加 `--validation off` | 2,693 s |
| 应用 `start_investigation` 归档并读出实例树（改用 MCP 后） | 123.6 s |
| 归档完成后第一次 `cad_tree`（出图会话另行冷开） | 120.3 s |

MCP 读出的组件树与 CLI 结果逐项相同，应用的实例路径也一致。0.58 起 `run` 跑完脚本后还要对整份设计求值（见下文 0.58.1 一节），整机上这一步远长于打开本身；关掉全量校验也不能把它降到打开会话的量级。导入因此改为 headless MCP `open` 后取 `component.list`，缓存键、失败不留缓存和诊断码不变。Windows 上 0.63.0 的打开耗时没有实测，0.53.0 的旧数据（上文）不能套用。导入关闭会话后，第一次几何查询还要再冷开一次；两者共用会话可以再省一次打开，尚未实现。

## 未测

| 项目 | 影响 | 已有线索 |
|---|---|---|
| 生产模型的深层嵌套实例出图 | 子装配里的零件能否单独隔离、取景和打锚点 | 两层合成重复件已复验；尚未用受控整机的深层实例复测 |
| Windows 上 0.63.0 的整机打开耗时 | 导入和首次出图要等多久 | Linux 上 MCP `open` 约 2 分钟；0.53.0 时 Windows 的 MCP `open` 为 1,416–2,134 s |
| GLB 导出是否保留实例名和路径 | 以后做三维预览时能否按实例高亮 | 两版都有 `file.export {format:"glb"}`；应用目前不导出 GLB |
| roll 不为 0 的相机 | 以后需要倾斜构图时的锚点位置 | 应用的相机 roll 恒为 0，投影只验过这种情况 |
| 爆炸图整体流程 | 内层实例能否移开，出图后模型能否复原 | 导入的装配由一个刚性组整体固定，内层实例直接 `occurrence.move` 会被拒。应用在 `edit.checkpoint` 之后用 `joint.list` 读刚性组、逐个 `component.unlock`，再移动焦点件；回复带 `reverted: true`（被关节固定）或重查包围盒不在预期位置，就按失败处理。出图后 `edit.restore_checkpoint`，重查焦点件包围盒和刚性组，与移动前不同就把会话标为中断。只用假会话测过 |
| `edit.restore_checkpoint` 回复里的 `restored` | 没有这个字段时，每张爆炸图都会让会话中断 | 源码的 `CheckpointResult.restored` 只在还原时给出，两版相同；应用要求它为 `true` |
| 还原前后刚性组是否逐项相同 | 有任何不同，会话都会中断 | 应用整段比较 `joint.list` 的 `rigid_groups`，`id`、`name`、`component`、`members` 和顺序都要相同 |
| 移动嵌套实例时，同一子装配的其他实例会不会跟着移开 | 爆炸图里不该动的零件被移走 | `occurrence.move` 的说明写着 “Nested occurrence definitions remain shared”；应用只核对焦点件本身到了预期位置 |
| 整机建检查点和还原的耗时、内存 | 出一张爆炸图要等多久，内存够不够 | 检查点保存整份设计和撤销历史，最多留 16 个 |
| `inspect.section` 剖掉法向哪一侧，`flip` 起什么作用 | 剖错一侧就看不到要看的位置 | 源码说明：每个平面隐藏法向正侧的部分；`flip` 改为隐藏另一侧，平面不动。应用不传 `flip`，`normal` 指向要剖掉的一侧 |
| 无界面截图有没有画出封口的剖面 | 剖面显示成空心还是实心 | `screenshot` 工具说明写着会画出当前剖切并给剖面封口 |
| 射线起点在实体内部时 `view.pick` 返回什么 | 横跨剖切面的零件能否挡住后面的焦点件 | `view.pick` 对实体不按剖切过滤。应用把射线起点挪到剖切面上，并丢掉法向一侧的命中 |
| 出图自检的背景色与阈值 | 白模细节图被误判为空帧，或真空帧漏判 | 与所在行两端像素色差都大于 24 的算内容，不到 0.5% 判为空帧；白模色 `#ECEFF3` 与背景的色差没量过，背景若不是纯色或上下渐变也可能漏判。焦点件可见部分不到画面 0.2% 时提示，整机图不查 |

## 0.58.1 实测（待跑）

0.55 起打开设计时直接复用已导入的 STEP 零件，0.58 称 STEP 导入回到接近 0.52 的速度。升级前在整机上重测打开耗时，并确认应用依赖的行为没变。

| 版本 | 下载包 | 包 SHA-256 | `solidcraft-cli.exe` SHA-256 |
|---|---|---|---|
| 0.58.1 | [solidcraft-cli-0.58.1-windows-x64.zip](https://github.com/tangency-labs/solidcraft/releases/download/v0.58.1/solidcraft-cli-0.58.1-windows-x64.zip)，129,495,935 B | `da3ca7c821f4b6359f982e50fedefcd08d94075eab44c6ebdd7a09a38cce931e` | `faa8bb7b1eadb1a266d4fe30938b91c2d2f890dfb1ad15af1d5bcd6e457ed11d`，386,323,968 B |

下载包与官方 `SHA256SUMS.txt` 一致，目录结构和四个许可文件与 0.53.0 相同，`scripts/stage_sidecars.mjs` 不用改。上游仓库已迁到 `tangency-labs/solidcraft`，旧地址会跳转。

**源码核对（tag v0.53.0 对 v0.58.1）。** 应用用到的命令、工具参数和输出字段都还在；相机投影（`crates/viewport/src/camera.rs`，正交时半高为 0.4 倍距离）和 `view.pick` 的输出没变。影响应用的有三处：

- CLI `run` 不带 `--allow-errors` 时，脚本跑完会再量一遍整份设计，有实体量不出就以退出码 1 结束。导入当时改为带 `--allow-errors`；这一步求值在整机上很慢，导入现已改用 MCP 打开后取实例树，见上文 0.63.0 一节。
- `occurrence.properties` 遇到量不出的实体不再整条失败，而是把它从 `bodies` 里去掉，写进 `unmeasured_bodies` 和 `warnings`。惯量改在精确曲面上积分，单次查询可能变慢。
- 导入能读偏置曲面、补出没有曲线的边、去掉零宽面，面数会变，面编号照旧不能跨版本使用。

| 候选命令 | 两版 | 说明 |
|---|---|---|
| `body_topology` 面级圆柱面的 `point` | 都有 | 面上一点，找不到时为 `null`；面级没有逐点法向，`plane_normal` 只给平面，圆柱面为 `null`（`ModelFace` 两版相同）。说明里写的 `normal` 指的就是 `plane_normal` |
| `body_topology`（`faces: "cylinders"`）的 `names`、`extent` | 都有 | 合并后的圆柱都带 `names`；`extent` 找不到面上点或边端点时省略（合并代码两版相同）。0.58 增加 `face_normal` 和 `edges` 过滤 |
| `inspect.classify_points` | 都有 | `{body, points（1–256 个世界坐标点）, face?}`，按点返回 `inside`、`outside` 或 `on`；`on` 带面名和指向材料外的单位法向，孔的法向朝轴。命令层两版相同 |
| `inspect.interference` | 都有 | 0.58 增加 `ignore_thread_engagement` 和 `thread_engagements` |
| `inspect.clearance` | 都有 | 0.58 增加 `pairs` 和 `ignore_thread_engagement` |
| `inspect.section` | 都有 | 改的是剖切显示，不返回几何；0.58 增加 `slice`、`save` |
| `file.export`（`glb`） | 都有，写出器两版相同 | 默认 `hierarchy: true`：实例节点用实例名，按装配逐层嵌套，不带实例 ID |
| `file.export_view_dxf` | 都有 | 只导出显示的实体；`curves: "arcs"` 写真圆和圆弧 |
| `open` 的 `geometry` | 都有 | 只对 OpenUSD 生效，STEP 会被拒，探针不测；0.58 新增 `body_index`，只导入一个实体 |
| `edit.checkpoint`、`edit.restore_checkpoint` | 都有 | 0.58 的还原增加 `keep` |
| `occurrence.move` | 都有，参数相同 | 导入的装配由一个刚性组整体固定（`file_import.rs` 的 `add_rigid_group`），内层实例直接移动会被拒，报“被刚性组固定”并附实例名 |
| `component.unlock` | 都有，参数相同 | `{component: id 或名称}`，去掉固定该组件内容的刚性组，返回 `{component, joints, rigid_group?}`；算一步撤销，检查点还原时一并撤回 |
| `joint.list` 的 `rigid_groups` | 都有 | 每个导入一行 `{id, name, component, members}`，用来找要解锁的组件，并核对还原后锁定状态没变 |

**基线。** 实例 ID 是否变化要和 0.53.0 读出的实例树比，`--baseline` 必填。用 0.53.0 的 CLI（下载地址和 SHA-256 见“固定的构件”）对同一份 STEP 跑一次 `component.list`，与应用导入时走的是同一条路径：

```powershell
$old_dir = "$env:LOCALAPPDATA\solidcraft-0.53.0"
New-Item -ItemType Directory -Force $old_dir | Out-Null
$old_zip = "$old_dir\solidcraft-cli-0.53.0-windows-x64.zip"
Invoke-WebRequest https://github.com/bherbruck/solidcraft/releases/download/v0.53.0/solidcraft-cli-0.53.0-windows-x64.zip -OutFile $old_zip
(Get-FileHash $old_zip).Hash   # 应为“固定的构件”里 0.53.0 的包 SHA-256
tar.exe -xf $old_zip -C $old_dir
$old = "$old_dir\solidcraft-cli-0.53.0-windows-x64\solidcraft-cli.exe"

$step = "$env:SOP_FIXTURE_DIR\<整机>.step"
$base_dir = "$env:LOCALAPPDATA\solidcraft-probe-baseline"
New-Item -ItemType Directory -Force $base_dir | Out-Null
'{"commands":[{"command":"component.list","params":{}}]}' | Set-Content -Encoding ascii "$base_dir\component-list.json"
& $old run "$base_dir\component-list.json" --in $step --results --quiet --json-out "$base_dir\baseline-0.53.0.json"
$LASTEXITCODE   # 应为 0
```

脚本文件用 ASCII 写，避免 Windows PowerShell 加字节序标记。整机冷读约 5–17 分钟，见“整机会话实测”。

**运行。** 在仓库根目录用 PowerShell 执行。输出目录不能在任何 Git 仓库或工作树里，探针先把路径解析成真实路径（处理 junction、subst、8.3 短名），上级目录含 `.git` 就拒绝运行：

```powershell
$dir = "$env:LOCALAPPDATA\solidcraft-0.58.1"
New-Item -ItemType Directory -Force $dir | Out-Null
$zip = "$dir\solidcraft-cli-0.58.1-windows-x64.zip"
Invoke-WebRequest https://github.com/tangency-labs/solidcraft/releases/download/v0.58.1/solidcraft-cli-0.58.1-windows-x64.zip -OutFile $zip
(Get-FileHash $zip).Hash   # 应为上表的包 SHA-256
tar.exe -xf $zip -C $dir
$exe = "$dir\solidcraft-cli-0.58.1-windows-x64\solidcraft-cli.exe"
(Get-FileHash $exe).Hash   # 应为上表的 exe SHA-256

$step = "$env:SOP_FIXTURE_DIR\<整机>.step"
cargo run -p sop-render --example solidcraft_probe -- `
  --solidcraft $exe --step $step --out "$env:LOCALAPPDATA\solidcraft-probe-0.58.1" `
  --baseline "$env:LOCALAPPDATA\solidcraft-probe-baseline\baseline-0.53.0.json" --focus 2/1052
```

不给 `--baseline`，或基线读不出实例树，探针直接报错退出。`--focus` 取上文整机会话实测用过的第二层实例；不传时自动取第一个带实体的第二层实例。探针依次做：读基线，CLI 冷读实例树，MCP 打开，对照两边的实例树，查焦点件属性并取最近的两个同级实例作上下文件，拾取两次，取景一次，按应用的流程出局部图正反面和整机图，核对重复实例和三层嵌套实例，取几何事实，跑候选命令，单独移动焦点件再复原，最后导出整机 GLB。

- 几何事实：先在焦点件、再在上下文件、再按实例树找一个带圆柱面的实体，对它跑 `body_topology` 的 `all` 和 `cylinders`，原样存成 `geom-body-topology-*.json`；再依次取圆柱，面级输出没有 `point` 或点落在轴线上的跳过，凑够三个样本为止，各在面上取一点并沿径向往两侧各偏一点，跑 `inspect.classify_points`，存成 `geom-classify-points.json`。
- 移动再复原：`edit.checkpoint` 之后用 `joint.list` 读刚性组，逐个 `component.unlock`，再把焦点件沿 Z 上移 50 mm，量一次位置，`edit.restore_checkpoint` 后再量一次，最后重读刚性组，与解锁前比。
- 输出：每做完一段就重写 `summary.md`、`probe.json` 和 `raw-errors.json`，中途出错也保留已测的部分。`summary.md` 和 `probe.json` 只写结论、错误类别和实例 ID；报错原文可能带零件名、实体名和路径，只写进 `raw-errors.json`，摘要里注明是第几条。其余 JSON、PNG、SVG、DXF 和 GLB 是原始输出，同样只留在本机。

**记录。** 从 `summary.md` 抄到本节，只抄数值和实例 ID，不抄零件名：

- 耗时表全部行，并与“整机会话实测”的 0.53.0 记录对照；
- `solidcraft-cli.exe` 打开模型时的峰值内存（任务管理器，可选）；
- 截图渲染器：`gpu`、`gpu-software` 或 `cpu`；
- 焦点件和同级实例的 `occurrence.properties` 里 `unmeasured_bodies`、`warnings` 的数量；
- 核对表和候选命令表的结论。

**验收。** 下列都满足才算通过：

1. 打开耗时：`MCP open` 短于 0.53.0 最快的一次 1,416 s，`CLI run component.list` 不长于 989 s。
2. 实例树：`MCP 实例树与 CLI 一致` 和 `实例树与 --baseline 一致` 都通过。后者不通过说明实例 ID 变了，已有项目里存的实例路径会指错零件，不能直接升级。
3. 投影和拾取锚点：`local-front`、`local-back`、`nested-front` 的“锚点落在焦点件上”通过，打开同名 `.svg`，绿色尖端都落在着色的焦点件表面上。这说明 `camera.rs` 的 `projection_matches_solidcraft_probe` 固定的投影公式在新版截图上仍成立，该单元测试本身不调用 SolidCraft。
4. 重复实例和三层嵌套实例：`重复实例拾取各自命中`、`三层嵌套实例拾取返回完整路径` 通过。两项只比较实例路径和实体名，不比较面编号。
5. 显示和模型状态：`出图后会话未中断` 通过，摘要里没有“取消隔离”“清除剖切”失败的记录；`解锁刚性组后 occurrence.move 上移 50 mm，edit.restore_checkpoint 复原位置` 和 `还原检查点后刚性组与解锁前相同` 通过。
6. 几何事实：候选命令表里 `body_topology（faces: all）` 写明圆柱面带 `point`、`body_topology（faces: cylinders）` 写明带 `names` 和 `extent`；`classify_points` 那条核对通过，即至少有一个有效样本，且每个样本面上的点为 `on` 且带法向，径向两侧的点一内一外，并与法向方向一致。没有有效样本时该条为“未判定”，不算通过。
7. 候选命令：每条给出可用或不可用。不可用时看说明里的错误类别：“命令不存在（unknown command）”才是没有这条命令；“命令报错”多半是参数被拒，按序号到 `raw-errors.json` 看原文，回报后修正探针再测。

**钉版。** 通过后把记录填进本节，更新“固定的构件”和开头的结论，再合并本次改动里升级 `scripts/sidecars.json` 的最后一个提交。不通过就丢掉这个提交；前面的适配在 0.53.0 下同样成立。

## 出图并发与下一轮

人工和 Agent 的出图排进同一条串行队列，共用一个模型会话。同一页同一图位还在排队的旧作业被新请求替代；已在出图的作业不被打断，出完后由排在后面的作业覆盖。双面作业两面都出完后才挂图，挂图在存储写锁内进行：先核对作业没被取消、STEP 原件没换，再读最新的工序页挂上，渲染期间对配方或其他图位的改动不会被旧快照覆盖。Agent 出的图是待确认的草稿，确认前该图位又出过图时草稿不再成立，确认时记为撤回。项目还有没出完的图时，生成返回冲突。

待处理的可靠性事项，按优先级：

1. **作业跨重启身份。** 当前作业仅保存在进程内，序号可能被下次启动复用。改用不会重用的作业标识，旧对话卡明确显示“已中断/已过期”；终态历史按项目限量，不能清理进行中的作业。
2. **故障记录。** 在本机提供按作业号检索的详细日志与保留规则，不把路径和引擎原始输出传进 Agent 对话。

### 作业诊断与工作簿快照

失败的出图状态通过网页 REST 和项目内 MCP `render_status` 返回相同的失败代码和下一步提示。不回显内核 stderr、临时路径或归档错误原文。 工作簿仍在归档但未复制到项目目录时，Agent 只收到下载提示，不接收本地文件名和路径。原因区分用户取消、所属一轮停止、排队替代、图位冲突、工序页或 STEP 变化、归档 STEP 原件与导入记录不符、引擎不可用/超时/拒绝以及本机存储故障。

生成 XLSX 时，将受控模板、版式、页面、图像和草稿标识的输入摘要与具体修订一同登记。签审接口对照这份输入快照：一致为 `current`，输入变了为 `stale`，旧档、Excel 回传或当前输入不可读为 `unknown`。快照不比较两个 XLSX 的单元格差异，也不推进审计、确认、署名或放行。相同 XLSX 可复用原修订；确认字节无误后，可登记最近一次成功生成所用的输入。

公开双圆柱＋旧 XLS 验收里，BOM 的一行给两件，工程师的工序分料也显式输入两件。测试操作者指定 `2/5`、上视白模和 A02 的第二图位，最后解析 XLSX 验证同一 PNG。
