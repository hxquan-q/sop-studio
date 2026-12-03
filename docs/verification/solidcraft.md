# SolidCraft 几何引擎选版

结论：应用固定使用 SolidCraft **v0.53.0 独立 CLI**。单件拾取、显隐、无界面出图和装配实例查询都已实测可用；整机会话里的遮挡拾取、首图与热图耗时、GLB 实例名还没测，接入出图前要补上（见“未测”）。v0.44.1 留作兼容基线，v0.43.0 没有 `view.pick`，不再使用。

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

## 调用约定

批处理，每步结果依序写入 JSON 数组；成功退出码 0，失败退出码 1，stderr 为 `error: step N (<命令>): …`：

```text
solidcraft-cli run <script.json> --in <文件.step> --results --json-out <out.json>
```

`script.json` 的格式是 `{"commands":[{"command":"<id>","params":{…}}]}`。

出图：

```text
solidcraft-cli snapshot --in <文件> --out <png> --width W --height H \
  --camera '{"target":[x,y,z],"yaw":弧度,"pitch":弧度,"distance":mm[,"fov":弧度]}' \
  --no-grid --no-axes [--body 名称:color=#rrggbb] [--body 名称:opacity=0.3]
```

`--body` 只改外观，不能当实体身份用；实体身份只认 `view.pick` 返回的 `occurrence`、`occurrence_name`、`body` 和 `component.list` 的实例树。

整机加载一次要 10–16 分钟，不能每张图重新加载。两条路：常驻 `mcp --headless --allow-path <输出目录> --structured`（stdio JSON-RPC，先 `open`，再逐条执行），或单次 `run` 把一批命令一起跑完、结果按 STEP 文件摘要缓存。常驻进程还没在整机上跑通。

## 锚点投影

CLI 没有三维点到像素的投影命令，应用自己算。相机位置：

```text
eye = target + distance · (−sin yaw · cos pitch, −cos yaw · cos pitch, sin pitch)
```

Z 轴朝上。不给 `fov` 时是正交投影：图高对应 `0.8 · distance` mm，`target` 落在图像中心，比例尺为 `图高像素 ÷ (0.8 · distance)` px/mm。

用单件俯视图核对：800 px、distance 40 mm，理论 25 px/mm；实测环心 (399.5, 399.5)，外圈半径 168 px（理论 168.75），误差小于 1 px。

## 许可与分发

- 本体 MIT OR Apache-2.0，几何内核 solidcore 为 Apache-2.0；第三方依赖均为宽松许可，含 GPL/LGPL 的只有可选择 MIT 或 Apache 的双许可项。
- 随应用分发时附上 `LICENSE-MIT`、`LICENSE-APACHE`、`NOTICE`、`THIRD-PARTY-LICENSES.txt`（也可用 `solidcraft-cli licences` 导出）。
- 名称、logo、图标受 `LICENSE-BRAND` 约束，不在上述授权内：产品不得用 SolidCraft 的名称或 logo 做品牌。

## 未测

接入整书出图前要补测：

| 项目 | 影响 | 已有线索 |
|---|---|---|
| 整机中拾取能否区分重复实例 | 锚点和点选能否落到正确实例 | 单件返回了 `occurrence` 与 `occurrence_name` |
| 整机遮挡下是否返回最近实体 | 局部图的锚点是否可见 | 按包围盒推断，竖直射线会先命中上方壳体；“隐藏后穿透”已在单件上验证 |
| 同一会话首图与热图耗时 | 整书出图总时长 | 只有单件单进程冷出图数据 |
| GLB 导出是否保留实例名和路径 | 前端三维预览能否按实例高亮 | 两版都有 `file.export {format:"glb"}` |
| 投影轴向及 yaw、roll 不为 0 | 侧视和斜视图的锚点位置 | 只验了对称俯视图 |
| 清空导入缓存后的冷加载耗时 | 首次导入的等待时间 | 现有两次测量缓存条件不同 |
