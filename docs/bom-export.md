# 按 BOM 图单导出装配图

先在 Studio 中导入生产 BOM、工艺路线和 STEP 原件。也可以用 `sop new --step` 新建项目。只有装配树 JSON、没有 STEP 原件的项目不能出图。

## 查行和实例

在 `sop.exe` 所在目录打开 PowerShell。用 `projects` 查项目编号，再把示例里的 `p1` 换成实际编号。

```powershell
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$store = "$env:APPDATA\io.sopstudio.desktop\store"
.\sop.exe projects --store $store
$project = 'p1'
$report = .\sop.exe bom list --store $store $project --json | ConvertFrom-Json
$report.rows | Format-Table bomRow, name, state, count
($report.rows | Where-Object bomRow -eq 2).candidates | Format-List component, occurrences
```

`row` 指生产 BOM 的工作表行号。`occurrences` 是该行在 STEP 里的完整实例路径。同款零件有多件时，按工序核对实际位置，不按清单顺序取前几件。用 `bom near` 查每一件旁边是什么，选出要画的几行都在的那一处：

```powershell
.\sop.exe bom near --store $store $project --row 2
.\sop.exe bom near --store $store $project --occurrences 2/4
```

每件附包围盒的中心和尺寸（世界坐标，毫米），可用来定取景中心。挨着按包围盒判断（相距不超过 1 mm），不证明接触或装配关系。没对上的行没有认定的实例，只报差异。

## 从装配查看器带入选件和视角

用同一份 STEP 和生产 BOM 打开装配。在清单里勾选这张图要画的实例，切到正交视图，调整角度和缩放，按 `Ctrl+S` 保存 `.view.json`。逐处定位只改变镜头，仍勾选四处就会带入四处。只画一处时，展开该行并只勾选那一处。用 `Ctrl+L` 可以在原装配中恢复选件和镜头。

### 转换一张图或整本工位视图册

项目需登记同一份 STEP 和生产 BOM 原件。可以给 `--view` 一份 `.view.json`，也可以给 `--viewbook` 一份完整的工位视图册，每次只能选一种输入。两种文件上限均为 16 MiB。

查看器的完整视图册保存在 `%LOCALAPPDATA%\BomDesktop\viewbooks\`，文件名是根据原件摘要计算的编号。复制对应文件时可改名为 `viewbook.json`。请看文件内容，批量导出 PNG 时生成的同名图片索引缺少快照，不能转回图单。

完整视图册的版本为 1，包含 `step_sha256`、`bom_sha256` 和按工位顺序排列的 `entries`。每项有 `id`、`name`、`note`、`updatedAtMs` 和 `snapshot`。时间也可写成 `updated_at_ms`。出图使用当前条目名称，保留重命名结果。一本可转 1 至 16 张，标题去掉首尾空白后必须非空、单行、互不重复，最长 120 字。每项都要有 `transformSha256`，各条目的原件和安装变换摘要必须一致。

```powershell
# 单张时把下一行的 --viewbook .\viewbook.json 改成 --view .\安装位.view.json
$plan = .\sop.exe bom plan --store $store $project --viewbook .\viewbook.json
if ($LASTEXITCODE -ne 0) { throw '请按报错核对视图、原件与复核状态' }
$output = Join-Path $PWD '工位图单.json'
if (Test-Path -LiteralPath $output) { throw '图单已存在，请换个文件名' }
[IO.File]::WriteAllText($output, ($plan -join [Environment]::NewLine), [Text.UTF8Encoding]::new($false))
.\sop.exe bom export --store $store $project --plan $output --out .\工位图
```

转换先按完整名称链定位实例，再核对 BOM 行号、料号、选中的安装位置及参照件。每张最多 8 行，选件与参照合计最多 128 个实例。保留 `source` 和整组 `kind: "viewer"` 视图，按原顺序一起交给 `sop bom export` 或 `cad_bom_export`。多张时还要保留每张的 `selectionSha256`，用来定位被调序、改名或更换选件和参照的视图。不能混入手写视图。任一条目转换失败时整册拒绝，按序号、标题和原因修正后重新转换。出图期间会再次核对原件、项目复核结论和实际装配。查看器图单出图失败时整批不发布。

### 保存前核对画面

- 选用「仅选件」或「局部关系」，隐藏未选件并恢复手动隐藏的遮挡件。局部关系中明确选择的背景件会成为 `context` 参照。清单外选件没有已认定的 BOM 行，需核对后按 BOM 勾选，或移出组合。
- 使用正交相机。转换保留观察方向、取景中心和高度，等比调整到每边 320 至 1600 像素。透视、翻转和滚转不能转换。
- 可保留一个剖切面。剖面原点和法向采用装配世界坐标，法向指向被剖去的一侧。需要看到封口时，从被剖去的一侧观察。多面剖切需先关到只剩一面。
- 查看器白模开关映射为 Studio 的 `whiteModel`。没有参照时焦点也是白模，带参照时按 Studio 规则区分焦点和参照。关闭白模时使用默认强调色。桌面的逐件颜色、棱边开关、标注偏移及定位小窗不随图单复制，保留这些效果可直接保存查看器图片。
- 将查看器拆解比例归零。查看器会给各个组件分配不同位移，图单的 `explode` 只能把焦点件整体平移。

## 写图单

把下面的内容存为 UTF-8 文件 `图单.json`。示例使用公开双圆柱样件，实际出图时换成上一步查到的行号和路径。

```json
{
  "views": [
    {
      "kind": "location",
      "title": "两处安装位置",
      "focus": [{"row": 2}]
    },
    {
      "kind": "exploded",
      "title": "第二件沿 Z 轴分离",
      "focus": [{"row": 2, "occurrences": ["2/5"]}],
      "context": ["2/4"],
      "direction": "isometric",
      "explode": {"direction": [0, 0, 1], "distance": 30}
    }
  ]
}
```

一份图单写 1 至 16 张图。每张图都要写 `kind`、`title` 和 `focus`。每张图可选 1 至 8 行，每行只写一次。省略 `occurrences` 选整行，不能传空数组。`context` 只放作为白模参照的实例路径，不把参照件算作目标。目标和参照不能重复或互相包含。参照件仍待复核时，核对清单会标明。

定位图最多有 512 个目标实例和 8 个参照。其余图的目标与参照合计最多 128 个实例。将定位图写在对应的局部图前面，后续图沿用最近一张定位图中各目标行的颜色。目标和参照共用同一个组件定义时，引擎可能无法分别着色，请按清单的警告和实例路径核对。

| `kind` | 用途 | 选件和取景 |
|---|---|---|
| `location` | 整机定位 | 自动找方向、按行着色并标行号。未给参照时自动选择最大件。只出定位图。 |
| `assembly` | 局部装配 | 把要装的零件放在 `focus`，把底座等放在 `context`。 |
| `pair` | 装配关系 | 指定至少两件目标，或同时指定目标和参照。 |
| `prefab` | 预制组件 | 选子装配实例或需要一起展示的几件，保留 STEP 中的相对位置。 |
| `part` | 单件 | 只选一件，不带参照。 |
| `exploded` | 爆炸分解 | 给出 `context` 和 `explode`。目标一起平移，参照不动。图示位移不代表已验证的装配路径。 |
| `foolproof` | 防错细节 | 选能看清缺口、方向或端面的视角。正确朝向以工艺文件为准。 |

除 `location` 外，可按需要指定：

- `direction` 取 `isometric`、`front`、`top` 或 `right`。`side` 取 `front` 或 `back`。正反对照分两张写。
- 自定义观察方向用 `viewDirection`，给出从相机指向目标的世界坐标非零向量。只支持正面，不能同时给 `direction`。
- 固定方向后，可用 `framing` 指定 `target` 三维坐标和 `distance` 距离，单位毫米。`size` 的 `width` 和 `height` 各为 320 至 1600 像素。
- `section` 给出世界坐标原点 `origin` 和非零法向 `normal`。可与 `viewDirection`、`framing` 同用，保留指定视角，不与固定机位 `direction` 或背面同用。
- 局部图的 `style` 可写 `whiteModel` 或 `accentModel`，省略时为强调色。`location` 不接受 `style`。
- `explode.direction` 是移动方向，不是观察方向。`explode.distance` 单位毫米。

[七种图的完整示例](../scripts/fixtures/bom-views.json)使用仓库的[合成 BOM](../scripts/fixtures/legacy-production-bom.xls)和[公开双圆柱 STEP](verification/solidcraft.md)。先用 `bom list` 核对第 2 行已认定的两件为 `2/4` 和 `2/5`。如果 STEP 文件名与图号相同，内核可能将父装配也命名为同一图号。此时先由工程师核对父子关系和件数，不要直接导出。

`assembly`、`pair`、`prefab` 和 `exploded` 会检查图中零件是否挨着，隔着其他件相连也算。分在几处时，清单的 `risks` 带 `detached`，`warnings` 列出各处的实例。这通常说明同款多件没有选到同一安装位。

对话里的 Agent 用 `cad_bom_export` 提交同样格式的图单，图归档到对话，不写入目录。

## 导出并核对

```powershell
.\sop.exe bom export --store $store $project --plan .\图单.json --out .\本次导出
if ($LASTEXITCODE -ne 0) { throw '导出失败，请核对上面的错误' }
Get-Content .\本次导出\manifest.json -Encoding UTF8 -Raw | ConvertFrom-Json | Select-Object -ExpandProperty views
```

`--out` 必须指向新目录。每条图目对应一个 PNG。核对 `manifest.json` 中的目标实例、遮挡和警告，再把图用于工序。加 `--json` 可从标准输出读取同一份清单。程序只打开一次模型，不需要启动 Agent，不会把图片写回工序页。

只有 `matched` 和 `confirmed` 的行可作目标。任一目标未对上、实例不属于指定行、出图期间复核依据变化，整批不导出。到 **项目设置 → 资料 → BOM 复核** 核对原件和差异，不要用旧图代替本次结果。
