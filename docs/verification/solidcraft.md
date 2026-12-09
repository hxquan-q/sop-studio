# SolidCraft 几何引擎选版

结论：应用固定使用 SolidCraft **v0.53.0 独立 CLI**，以常驻的无界面 MCP 会话出图。整机会话里的出图、遮挡下的拾取、重复实例和三层嵌套实例都已实测，整机局部图的正反两面已经挂进工作簿。还没测的是 GLB 实例名、roll 不为 0 的相机和以嵌套实例为焦点的出图（见“未测”）。v0.44.1 留作兼容基线，v0.43.0 没有 `view.pick`，不再使用。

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

**不把图挂到换过的模型上。** 每个出图作业用归档时保存的 SHA-256 核对实际文件；首次打开只读通过核对的独立 `.step` 副本，复用会话也重新检查原件。若从备份误恢复了不同文件，先恢复原件再手动重试。每张图挂到页上前，在存储锁内重查当前导入版本，不把图挂到已被替换的项目资料上。

**构图。** 局部图隔离焦点件和上下文件，用两者包围盒的并集取景，零件占画面 6/11，两侧留给标注；默认 yaw 0.6、pitch 0.55。整机图用 `render.camera.fit`。背面图把相机转到对侧（yaw 加 π、pitch 取反），双面请求拆成正面和背面两次出图，分占相邻两个图位。焦点件用 `#E8590C` 着色。

**出图尺寸。** 按面板 EMU 尺寸、96 dpi 的两倍出图（每像素 9525 EMU），长边不超过 4096 px，短边不小于 16 px。返回内容先校验 PNG 文件头。

**恢复显示。** 出图后逐项撤回本次改动：取消隔离、重新显示隐藏的实例、清除着色。撤回失败时会话标为中断。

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

## STEP 单位与嵌套实例

用 SolidCraft CLI 0.53.0 验收[公开双实例 STEP](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)的原始毫米、等价英寸及装配英寸/零件毫米三种表达。第二个实例的相机目标均为世界坐标 `[75, 0, 10] mm`，取景尺度、拾取坐标和工位引线一致。配方单位描述引擎输出，不表示源文件声明的单位。

另以合成子装配验证同一叶节点位于两个不同父路径时可以分别出图。旋转和平移后另一个实例仍按完整路径定位到正确世界坐标；关闭并重开模型后，同一图位的相机、锚点、引线和 PNG 一致。范围限这两份小样件，不推断所有混合单位或装配格式。

设置 `SOP_SOLIDCRAFT`（0.53.0 CLI）和 `SOP_PUBLIC_STEP`（上述公开 STEP），运行 `cargo test --locked -p sop-render --test native_step_units -- --ignored --test-threads=1`。

## 许可与分发

- 本体 MIT OR Apache-2.0，几何内核 solidcore 为 Apache-2.0；第三方依赖均为宽松许可，含 GPL/LGPL 的只有可选择 MIT 或 Apache 的双许可项。
- 随应用分发时附上 `LICENSE-MIT`、`LICENSE-APACHE`、`NOTICE`、`THIRD-PARTY-LICENSES.txt`（也可用 `solidcraft-cli licences` 导出）。
- 名称、logo、图标受 `LICENSE-BRAND` 约束，不在上述授权内：产品不得用 SolidCraft 的名称或 logo 做品牌。

## 未测

| 项目 | 影响 | 已有线索 |
|---|---|---|
| MCP `open` 比 CLI `run` 慢的原因 | 首次出图要等多久 | CLI 解析加网格 280–306 s，MCP `open` 1,416–2,134 s |
| GLB 导出是否保留实例名和路径 | 以后做三维预览时能否按实例高亮 | 两版都有 `file.export {format:"glb"}`；应用目前不导出 GLB |
| roll 不为 0 的相机 | 以后需要倾斜构图时的锚点位置 | 应用的相机 roll 恒为 0，投影只验过这种情况 |
