---
name: sop-bom-figures
description: 用 SOP Studio 的 sop 命令行，按 BOM 行在 STEP 整机里找到零件并画装配图。工程师给出 BOM 行号、图号或零件名，问零件装在哪、要整机定位图、局部装配图、装配关系图、爆炸图、剖面图、防错图，或要给一道工序配一套图时使用。
---

# 按 BOM 行找零件和出装配图

`sop` 读 SOP Studio 里已经导入的项目，不用打开界面。本技能只用 `sop projects` 和 `sop bom` 下的 `list`、`near`、`render`、`plan`、`export`，这几条不改项目，也不能确认复核结论。

## 先守住这几条

- 只画对上的行，`state` 是 `matched` 或 `confirmed`。其余的停下，不出图，也不拿候选的位置回答「装在哪里」：
  - `needsReview`（待复核）：把 `differences` 原样告诉工程师，请他在 SOP Studio 的「项目设置 → 资料」确认或否认。
  - `notFound`（没找到）：告诉工程师图纸里没有候选，请他在 SOP Studio 的对话里让 Agent 提出候选，再去复核。
- 不绕过复核：不换别的行顶替，不把要装但没对上的件改放 `context`，不运行 `sop new`、`import`、`generate`、`upload`，不自己写别名表新建项目，不直接调用 `solidcraft-cli`。
- 退出码不是 0 就是没成功（`render` 有行没对上时除外，见下文），照错误信息处理，不用旧图代替。
- 图片要打开看过才算核对。看不了图片时写明「待人工核图」。
- 图名和说明只写有依据的内容。扭矩、尺寸、装配先后和朝向对错以工艺文件为准，不从图上推断。
- 图纸和 BOM 是受控资料。结果只写到工程师指定的目录，不上传，也不发给别的服务。

## 准备

`sop.exe` 随 SOP Studio 附带，按这个顺序找：命令 `sop`；本技能所在的 `skills` 目录旁边；`%LOCALAPPDATA%\SOP Studio\sop.exe`。都没有就问工程师放在哪里，不搜全盘。

PowerShell：

```powershell
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$sop = "$env:LOCALAPPDATA\SOP Studio\sop.exe"
$store = "$env:APPDATA\io.sopstudio.desktop\store"
& $sop projects --store $store
```

Git Bash：

```bash
sop="$LOCALAPPDATA/SOP Studio/sop.exe"; store="$APPDATA/io.sopstudio.desktop/store"
"$sop" projects --store "$store"
```

下文的 `<项目>` 是列出来的项目编号。没有要用的产品时，请工程师先在 SOP Studio 导入 BOM 和 STEP。安装目录里没有 `sop.exe`，或它不认识 `bom near`，说明版本旧，请工程师更新。

`near`、`render`、`export` 每次都要重新打开整机模型，大装配一两分钟起，第一次可能要 20 至 40 分钟。放后台跑，超时至少留 1 小时，一次只跑一个，中途不重复启动。进度写在标准错误里，用 `--json` 时不要加 `2>&1`，否则存下来的不是合法 JSON。

## 查行

```
sop bom list --store <存储> <项目> --find <图号、料号、名称或规格>
sop bom list --store <存储> <项目> --find <文字> --json
```

`bomRow` 是 BOM 工作表的行号，后面都用它。加 `--json` 时，`candidates[].occurrences` 是 `2/5` 这样的实例路径：对上的行是认定的每一件，待复核的行只是候选，不能写进图单。整份 BOM 的 JSON 很长，先用 `--find` 缩小范围。

工程师只说了工序时，从他指定的工艺文件读这道工序装哪些料、各几件，再逐项查行。出图后说明是按什么选的，请他核对。

## 只问在哪里

```
sop bom render --store <存储> <项目> --rows 24,25 --out <目录> --json
```

一次最多 8 行，自动出一张整机定位图，再给最多 4 行各出一张局部放大；没有放大图的行在 `detailOmittedRows`。有行没对上时退出码是 1，但其他行的图已经出好可以用，没有 `drawn` 的行按 `state` 告诉工程师，不用重跑。工程师要看待复核的候选长什么样时用 `--candidate <行号>`，图名会标明「候选，待复核」，不能当正式图。

## 出整套装配图

工程师提供装配查看器文件时，先转换图单。单张运行 `sop bom plan --store <存储> <项目> --view <视图.view.json>`。整本运行 `sop bom plan --store <存储> <项目> --viewbook <视图册.json>`。两种输入互斥，均不超过 16 MiB。完整视图册每项带 `snapshot`，导图目录中的同名图片索引不能用于转换。

核对每张图勾选的全部实例。整册 1 至 16 张，按条目顺序和当前名称出图，名称不可空白或重复。成功后将标准输出按 UTF-8 保存为新图单，保留 `source` 和全部 `viewer` 视图，多张时逐张保留 `selectionSha256`，从第 3 步继续。失败时报告序号、标题和原因。清单外选件不能代作参照，查看器拆解比例需归零，多面剖切只能保留一面。

1. **选同一安装位**。同款有多件时，局部图只画一处，不取列表里的前几件。从最小的零件查起，通常是螺钉：

   ```
   sop bom near --store <存储> <项目> --row <螺钉行号>
   ```

   一次列出这一行的每一件，下面缩进的是挨着它的零件，都带所属 BOM 行、包围盒中心和尺寸（世界坐标，毫米）。穿在它里面的排在前面，腔体、底板这类大件排在最后。找到一件，它旁边同时有这张图要画的其他行，就用这几条路径。没有就换一种零件查；仍找不到时告诉工程师没有依据，不硬凑。只查某几件时用 `--occurrences 2/5,2/9`。先存成文件再看，免得重跑；要写脚本筛时加 `--json`。
   - 只有标着「（待复核）」的行（JSON 里 `matchState` 不是 `matched` 或 `confirmed`）的件不能当焦点；同时有对上的行时，按对上的那一行画。前面工序已装好的底座没对上，或没有 BOM 行时，可以作灰色参照，交付时说明它没核实，图名里不写它的名称和图号。
   - 挨着按包围盒相距 1 mm 以内算，不证明接触或装配关系。每件最多列 20 个邻件，更多时会写「共 N 件，只列前 20 件」，后面的大件没列出来，改查那一件或更小的件。
2. **写图单**，存为 UTF-8 的 JSON，格式见下一节。只出回答得了具体问题的图，不必七种凑齐。
3. **出图**：

   ```
   sop bom export --store <存储> <项目> --plan <图单.json> --out <新目录> --json
   ```

   `--out` 不能是已有的目录。有一行没对上，或有一张画不出来，整批都不保存，按错误改好重跑。
4. **核图**。逐张打开图片，看能不能回答图名里的问题，再看同一项的 `risks` 和 `warnings`：
   - `detached`：零件分在几处互不挨着，多半选错了安装位，回到第 1 步。有意并排画几处的除外。
   - `occluded`、`unconfirmed`：焦点被挡住或没证实看得见。换视角、加剖面，或去掉挡住的参照。
   - `smallFocus`、`possibleCrop`：焦点偏小或可能被裁，只是提示。打开图能看清零件和装入位置、没有裁掉要看的部分，就保留，不为消掉提示反复重拍；看不清再减少参照或调 `framing`。
   - `warnings` 提到待复核的候选或 BOM 差异时，原样告诉工程师；提到无法单独着色时，图上颜色和图名不符，把同款的另一件移出 `context` 或分成两张图。

   手写图单可以只重交不合格的图，沿用颜色时连同定位图一起交。查看器图单要在查看器修正后重新整份转换和提交，不能删图或调序。每次重跑都要重新打开模型，拿不准视角时可把两到四种机位写在同一份手写图单里。最多重跑两次，仍有问题须说明卡在哪里。
   试画放临时目录，工程师指定的目录里只留最后选定的图和对应的 `manifest.json`。
5. **交付**：列出每张图的文件、回答的问题、BOM 行和实例路径，再列没对上的行和没核实的内容。

## 图单

```json
{
  "views": [
    {
      "kind": "location",
      "title": "支架（黄）和螺钉（红）的安装位置",
      "focus": [{"row": 10}, {"row": 11}]
    },
    {
      "kind": "exploded",
      "title": "螺钉（红）从支架上方装入",
      "focus": [{"row": 11, "occurrences": ["2/5"]}],
      "context": ["2/4", "2/1"],
      "viewDirection": [-0.6, 0.5, -0.6],
      "framing": {"target": [40, 25, 10], "distance": 90},
      "explode": {"direction": [0, 0, 1], "distance": 25}
    }
  ]
}
```

一份 1 至 16 张，每张都要有 `kind`、`title`、`focus`。`focus` 每张 1 至 8 行，一行只写一次；省略 `occurrences` 就画整行。`context` 是灰色参照的实例路径，不能和 `focus` 重复或互相包含。

| `kind` | 回答什么 | 怎么选 |
|---|---|---|
| `location` | 装在整机哪里 | 放最前，列全后面会用到的行，后面的图沿用它的颜色。只能写 `focus` 和 `context`，自动取景 |
| `assembly` | 装到什么上面、朝哪边 | 要装的放 `focus`，底座放 `context` |
| `pair` | 两件怎么贴合 | 至少两件，或一件加 `context`。装好后互相遮住的加 `section`，这时不带大件 |
| `exploded` | 先后和叠放次序 | `context` 和 `explode` 必填。`focus` 整体移开、`context` 不动：只想拉开螺钉时，`focus` 只放螺钉，它穿过的零件放 `context` |
| `prefab` | 预制组件 | 子装配，或要一起展示的几件 |
| `part` | 单件外形 | 只选一件，不带 `context` |
| `foolproof` | 缺口、极性等防错特征 | 选能看清特征的视角 |

颜色依次是黄、红、绿、蓝、紫、橙、青、粉，按 `location` 里各行的先后分配。定位图只在圈旁标 BOM 行号，其他图什么都不标，所以每张图都把颜色写进 `title`。

除 `location` 外都可以加：

- `direction`：`isometric`、`front`、`top`、`right`；`side: "back"` 取反方向。不填时自动避开遮挡。
- `viewDirection` 决定相机指向目标的世界坐标方向。支持与剖面同用，不能与 `direction` 或背面同用。
- `framing`：`target` 是画面中心，`distance` 是相机距离，毫米，画面高度约为距离的 0.8 倍。必须同时给 `direction` 或 `viewDirection`。参照是整机腔体时零件会很小，要用它放大，`target` 取 `bom near` 列出的焦点件中心。`distance` 先取画面里要看的那几件总高度或总宽度的 2 倍左右。爆炸图要按移开后的位置取：中心再加移开距离的一半，总高度也加上移开距离。
- `section` 的 `origin` 是剖面上的点，`normal` 指向要去掉的一侧。要看封口时从被剖去的一侧观察。固定视线用 `viewDirection`，放大局部再给 `framing`。剖视不用 `direction` 或背面。
- 局部图的 `style` 可选 `whiteModel` 或 `accentModel`，省略时使用强调色。白模沿用 Studio 的焦点和参照规则，不复制查看器的手动行色或棱边设置。
- `explode`：`direction` 是移开的方向，也就是装入方向的反方向；省略时从 `context` 中心指向 `focus` 中心。`distance` 毫米，省略时取焦点件包围盒的对角线长。紧固件沿自身轴线、从钉头一侧退出：用 `near` 的中心和尺寸看螺钉露在被紧固件外面的是哪一端，再打开图核对钉头朝向。斜着装或看不出来时请工程师给方向。移开的样子不代表已验证的装配路径。
- `size`：`width`、`height` 各 320 至 1600。
