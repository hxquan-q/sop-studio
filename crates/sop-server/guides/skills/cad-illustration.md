# 技能：给工序配 SolidCraft 白模图（cad-illustration）

给操作员看的不是零件目录。先用一句话写清这道工序的图要回答什么，例如「支架装在底板哪一侧，缺口朝哪里」。一张图只承担一个这样的任务。

## 工序装配双图

看安装位置和配合关系时，优先用 `cad_assembly_views`。定位图保留腔体、基座或方向参照，`focus` 只放本工序装的实例，`context` 放腔体或基座和紧固件参照。`detail` 从同一批焦点选出一处安装组，`detailContext` 补局部紧固件或相邻件。不能用孤立零件代替配合图。两个视角分别用 `direction` / `detailDirection`，或分别改用 `viewDirection` / `detailViewDirection`，从开口侧和侧向核对。

- 已分料的工序先用 `assembly_materials({pageId})` 查每项物料的 `qtyPage`、`qtyProduct`、`bomRow`、`drawingNo`、`specification`、`occurrences`、`reliable`、`weak`、`contested`、`weakTotal`、`contestedTotal`、`designationDraft`、`cadSelection` 和 `reason`。`status` 为 `needsReview` 时看 `differences`；为 `needsDesignation`，或 `reason` 为 `noCandidates`、`tooFewReliableInstances` 时也按 `bom-allocation` 调查：对不上的行先请工程师复核，确认后再用 `write_page` 把本页实例写进该物料的 `occurrences` 草稿；这一行没确认前不给它出图，其他物料和工序照常做。候选多于分料时，对照工序原文、前序用料、相邻件位姿和实测接触关系；不能按候选顺序截取。
- 指认齐本工序实例后按这个顺序出图：用已指认或可靠的实例调用 `cad_assembly_views` 试拍，用 `view_image({artifactSha256})` 逐张核对颜色分组、遮挡和小零件；不满意按该图返回的 `retake` 重拍，确认后把每张图的 `reuse` 补上 `slot`（或 `cell`）调用 `render` 正式出图，再用 `render_status` 和 `view_image` 核对。局部配合图一组一张：一次 `detail` 选一组安装组；多组分别试拍，或在 `render` 里用 `cell` 分格排入同一图位。
- 两图沿用同一实例标签。强调色的 `label` 可明确给出 `1:名称`（黄）、`2:名称`（红）、`3:名称`（绿）、`4:名称`（蓝）、`5:名称`（紫）、`6:名称`（橙）、`7:名称`（青）、`8:名称`（粉）。装配定位图中已核实为同一规格的一组实例填相同标签，不在每个标签手填数量；Studio 按相同标签和相同组件定义汇总此视图的实际选中实例，标注指向一处代表位置；需要逐孔编号和定位时用 `perHole`。白模是环境参照。共享定义无法区分时看 `findings` 和真实图片，不按颜色认件或计数。
- 在 `views` 中分别核对 `location` 的基准和安装位、`detail` 的搭接轮廓和朝向。定位图中小零件用局部图补充，不能为放大目标丢掉定位参照。焦点互相遮挡时保留配合的双方，换侧向观察；用 `view_image({artifactSha256})` 可回看其中一张。`surfaceHit` 只说明命中，不证明整件可见。图像不能证明夹紧力、尺寸或工步顺序。

## 按 BOM 行看零件在哪

工程师问某几行 BOM 对应哪些零件、装在哪时用 `cad_bom_views({bomRows})`，一次 1 到 8 行，每行一种颜色，返回整机定位图和每行一张局部放大（最多四张，其余行在 `detailOmittedRows`）。圈旁的数字是 BOM 行号：一行不超过 8 件时逐件圈出，更多时只圈一处代表件；双圈是局部放大的那一件。半透明的是被挡住的部分。只有 `matched` 和 `confirmed` 的行出图；`needsReview` 的行照 `differences` 告诉工程师并等他确认，不换行、不换工具绕过。工程师要求看候选时才传 `candidateRow`，图名以「候选，待复核」开头。`drawn.instances[].visible` 为 `false` 表示这一件在定位图里被挡住，或只露出不到一成；`omitted` 是没画的件数。返回 `status:"preparing"` 时等通知再用相同参数调用。这些图是独立预览，不挂工序。

画面里零件太小、局部图因时间不够没出（见 `detailOmittedRows`）时，改用下面的 `cad_bom_export`。

## 给一道工序出整套装配图

收到查看器图单时，按原顺序把 `source` 和所有 `viewer` 视图一起交给 `cad_bom_export`，多张时逐张保留 `selectionSha256`。缺少图单时，外部命令行可用 `sop bom plan --store <存储> <项目> --view <快照.view.json>` 或 `--viewbook <完整视图册.json>` 转换。内置 Agent 仅用 Studio 工具。完整视图册的每项带 `snapshot`，PNG 图片索引缺少这些数据。整册最多 16 张，标题取条目名称。遇到缺少来源、重复标题、原件或安装位置不一致，按序号和名称反馈，不能跳过失败条目。清单外选件需先核对 BOM，多面剖切仅保留一面，拆解比例需归零。

自行编制工序装配图、装配关系图或爆炸图时，用 `cad_bom_export({views})` 一次提交，不逐张试拍。只出回答得了具体问题的图，不必七种凑齐。

1. **定料**：`assembly_materials({pageId})` 读本工序每项物料的 `bomRow`、`occurrences` 和用量。只有 `matched`、`confirmed` 的行能作焦点；本工序要装的件没对上时，也不能改放 `context` 继续出图；前序已装好的腔体、基座没对上时可以作 `context` 白模参照，图名里不写它的名称和图号。有行没对上时先出其余的图，并把 `differences` 原样告诉工程师；没对上的零件是图里必不可少的主体时，等他复核后再出。本工序还没分料时，先按 `bom-allocation` 起草分料。工程师只要看图、不要写页时，用 `read_sheet` 读路线表里本工序的原文，再用 `bom` 找出要装的行，出图后说明是按什么选的，请他核对。本工序用量少于整机件数时，扣掉已分给其他工序的实例；分不出是哪几件时只画一处代表位置，并告诉工程师，不自己挑一批当作本工序的。
2. **选同一安装位**：同款有多件时，局部图只画一处，不按路径顺序取第一件。先从最小的那种零件里选一件（通常是螺钉），用 `cad_properties({occurrence,nearby:true})` 列出挨着它的零件和 BOM 行：本工序的行取列出的那几件，写进各行的 `occurrences`，承接件放 `context`。`insideShare` 大的穿在它里面，腔体这类大件排在最后。换一件再试，直到要画的几行都能在同一处找到；找不到时说明没有同一安装位的依据，不硬凑。大腔体参与时不用 `cad_group`，容易超时。
3. **定图**：
   - `location` 放在最前，回答装在整机哪里，之后的图沿用它给各行的颜色，所以 `focus` 列全后面各图会用到的行。其他图没有颜色图例，在 `title` 里写明，例如「支架（黄）」。
   - `assembly` 回答装到什么上面、朝哪边；`pair` 回答两件怎么贴合。装好后互相遮住的，加 `section`。
   - `exploded` 回答先后和叠放次序。`explode.direction` 是移开方向：紧固件沿自身轴线从钉头一侧退出，轴线用 `cad_relations({occurrence,mode:"fasteners"})` 查，有两段时直径大的是钉头，只返回一段时按承接件的位置判断；指向钉头的方向就是移开方向；已有 `cad_assembly_sequence` 时取 `insertionDirection` 的反方向。`focus` 会整体平移：只想把螺钉拉开时，`focus` 只放螺钉，它穿过的零件放 `context`。
   - `prefab` 画预制组件，`part` 画单件外形，`foolproof` 画缺口、极性等防错特征。朝向对错以工艺文件为准。各图图名只写有依据的内容，没核实过的螺纹孔、配合和朝向不写。
4. **定视角**。省略机位时由 Studio 避挡。焦点太小时，可用 `viewDirection` 和 `framing` 放大，`target` 取焦点件 `bounds` 的中心。剖视图可同时给一个 `section` 和上述机位。局部图的 `style` 可指定 `whiteModel` 或 `accentModel`，默认使用强调色。白模有参照时仍区分焦点与参照，不还原桌面逐件配色。
5. **提交后**：图单有错会整份拒绝并指出第几张，改好重交。返回 `jobId` 后结束本段，等完成通知，不轮询。
6. **核图**：`render_status({jobId})` 取回，有 `next` 时传 `offset` 续取，图片顺序与 `views` 一致。逐张看图能不能回答图名里的问题，再看 `risks` 和 `warnings`。`warnings` 里有待复核候选或 BOM 差异时，原样告诉工程师。
   - `detached`：零件分在几处互不挨着，多半选错了安装位，回到第 2 步；有意并排画几处时核对无误即可保留。
   - `occluded`、`unconfirmed`：看 `unclear` 列出的实例和 `blockedBy`，换视角、加剖视或去掉挡住的参照。
   - 遇到 `smallFocus`、`possibleCrop`，减少参照或沿用 `reuse` 中的 `viewDirection` 和 `framing` 调整 `distance`。剖视图也能按指定视线放大。

   `failed` 写明未生成的图和原因。手写图单可以单独重试，沿用原配色时要连同定位图一起重交。查看器图单只整批归档，须修正后整份重新转换，不能从中删图重交。同一张图改两次仍不行时说明原因。
7. **挂到工序页**：工程师要的是工序页配图时，把合格图的 `reuse` 补上 `slot` 调用 `render`，`label` 里的「第N行」改成零件名，同名不同规格的加上规格。只要看图时不挂。

## 独立展示与复合结构隔离渲染

只有 STEP、还没有工序页时，或需要**把一个装配件 / 多小 BOM 复合结构从整机里单独拎出来渲染（不要周边壳体背景，禁止用带大壳体的 framing 截区块冒充独立组件图）**时：

- **STEP 有对应子装配节点**：直接把子装配完整路径（`isAssembly: true`）放进 `focus`，`context` 留空（`[]`）。
- **多个小 BOM 组成且 STEP 拍平/跨节点**：先用 `cad_group({bomRows:[...], exclude:[腔体/底板]})` 聚出目标实例簇，核对 `coverage` 后直接沿用 `isolatedPreviewReuse`（全部成员放进 `focus`、`context: []`）做多视角 `cad_preview`，选定机位再走 `render`；需要同时看整机定位和独立组件时，用 `cad_assembly_views` 并置 `detailContext: []`（单个子装配另加 `detailIsolated: true`）。
- 预览返回 `isolated: true` 且 `hasContext: false` 才表示纯隔离无背景渲染。

需要独立展示多张预览图时用 `cad_gallery`，每次传 1 到 6 个 `views`，每个视图写 `subject`、简短图名 `intent` 和 `focus` 实例。每张图单独保存，点击对话里的图可放大查看。

- `part` 选一个零件，`detail` 选零件并用 `framing` 和观察方向框定局部，`assembly` 选子装配根节点（纯隔离渲染，不传 `context`）。
- `assemblyPart`、`assemblyPair` 分别选组合件与零件、两组装配。分色比较用两个互不包含的焦点，白模参照用 `context`。`prefab` 选多小 BOM 组成的预装复合结构（纯隔离渲染，自动按物料名分组着色）。
- 用 `cad_preview` 配 `style: "accentModel"` 试拍。共享定义限制着色时说明哪些实例共用外观。正式工序图另用 `render`。
- 逐张对照返回的图片与 `views`，核对焦点、参照关系、引线和裁切。漏收或需要放大时用 `view_image({artifactSha256})` 回看该视图的 `sha256`，可加 `crop:{x,y,width,height}`，不要用 STEP 摘要。回看的是原图，不是当前模型的新渲染；没收到的图不能声称已目检。

## 自主查清几何事实

主 Agent 对 `cad_assembly_groups` 当前页调用 `cad_group_views({inspectionId,groupId})`，换页或查过 `cad_completeness` 后先重取。依次核对定位图、示例紧固件局部图、紧固点投影图。看 `markerNote`、`markerCount` 和 `pointCount`；红圈可重合、被挡或在画外，不表示紧固顺序。不能把示例位置外推到全组。

按问题选择工具，查询和试拍不需要先写分料，也不要求工程师打开查看器。这些几何与试拍工具都读项目归档的 STEP：`render_targets` 的 `stepAvailable` 为 false 或只有实例清单时它们被拒，如实说明缺三维原件，不从名称或历史配图推断几何。首次打开大模型返回 `status: preparing` 时没有查询结果，先做其他独立工作或结束本段，主 Agent 收到就绪通知后再按需重试，不轮询。只组合相同 `stepSha256` 的证据，换源后重新定位。

- **在哪里**：`cad_tree({query})` 查完整装配树，`parent` 限定直接子级；查整个装配改用 `subtree`（含自身），可加 `bodiesOnly:true` 只列直属有实体的路径。`depth` 从顶层 1 起算，`subtreeOccurrenceCount` 和 `subtreeBodyCount` 含自身和全部后代，不随筛选变化。按 `next` 续传 `offset`。从拾取结果用 `bom({occurrence})` 反查当前路径的物料依据。从树或 BOM 抄完整 `occurrence` 给 `cad_properties`，比较 `bounds` 和 `placement.world`（世界坐标，毫米）。包围盒只用于定位，不能证明贴合、朝向正确或领料顺序。
- **被什么挡住**：`cad_pick({origin, direction})` 用世界坐标射线查原始装配第一处命中，返回最近命中，未命中为空。射线起点 `origin` 取在实体之外、朝着要查的位置：用 `cad_properties` 的 `bounds` 定位目标，沿探测方向的反方向退到装配外；也可用确认位于装配外的预览 `camera.eye`。核对 `hit.occurrence`，命中的是遮挡件时换探测方向或把遮挡件放入试拍的 `hidden`。要量装在内部的零件，加上它的完整路径 `cad_pick({origin,direction,occurrence})`：返回这条视线上该实例（含下级）的第一处命中和挡在它前面的 `blockedBy`；`hit` 为空说明这条视线没穿过它，按 `bounds` 中心重新瞄准，或只给 `cad_pick({occurrence})` 由 Studio 对准。试拍不会改变下一次射线查询；单条射线未命中不代表零件不存在。
- **完整性与漏装复核**：用 `cad_completeness({})`，按 `next` 续传 `offset`。`inventory` 对比生产 BOM 单机用量、可靠实例数、已定位实例数和孔位数；未知或有争用时回查 BOM，不把未定位当漏装。`site.review` 给出缺杆、附属件或方向差异的候选及参照。`materialLinks` 回查可能物料行；传 `bomRow` 逐页查该行的实例与位置，规格候选不等于已指认或已分料。方向相对于该项统一后的 `axis`；未知不判反装。跨件孔串和单体孔分列，`site` 不是 `cad_relations` 的 offset。主 Agent 用 `cad_review_site({inspectionId,site})` 出当前页某位置的复核图，翻页后先重取目标页。红圈仅表示孔轴投影，核对 `risks`、遮挡和预留孔用途，再向工程师说明差异。不得从没有候选推断整机齐套。
- **哪些零件的安装孔对齐**：用 `cad_relations({occurrence})` 查主件或子装配参与的孔串，按 `next` 续传 `offset`。每条保留其他实例的孔层；用层的完整 `occurrence` 和场景 `body` 回查孔与圆柱面。层的排列沿几何轴线，不代表安装顺序。无孔串不代表无连接；未检查项不能当作已排除。用已核实的实例选取配合图，不把孔层数当成物料数量。
- **哪件穿过哪一层**：`cad_relations({occurrence,mode:"fasteners"})` 从主件查安装组，也能从有杆部的实例反查。每个 `items` 项是一条孔串。`layers[].identity` 标出可能的螺母、垫圈等，`shaftCandidates` 按实例归并外圆柱段；`segments[].overlaps[].layer` 是从 0 开始的孔层下标，`lengthMm` 是轴向重叠量。`overlapsEveryLayer` 只表示每层都与某段有重叠，不表示贯穿全厚或夹紧。只关联列出的层。`diameterConflict` 表示杆段大于该层最窄孔径，须核实台阶和螺纹，不等于已证实干涉。`definitionFaces` 是首个放置的面名；复测实际位置用段的场景 `body`。`targetIdentity` 可核对查询对象的角色来源，`conflict` 为真时角色未定。`detailOmitted` 表示单组明细超出返回上限，不能据此推断成员。没有候选不等于漏装。
- **孔型与螺纹**：要复核某一组，用相同的 `occurrence` 和 `mode:"fit"`，`offset` 取 fasteners 页的 offset 加上该项从 0 开始的下标。核对 `stepSha256`、孔串起点和实例。`layers[].bore` 唯一匹配时给出通孔 `through` 或盲孔 `blind`，`feature` 保留入口、朝内方向、深度、沉孔和锥孔。通孔也能有螺纹；只有 `threadStatus:"explicit"` 才能引用 `feature.thread`。`unknown` 不能写成光孔，孔径差不能推出攻丝规格。`endSamples` 只在大件孔层两端外侧采样轴心和近壁点，不能据此确定通盲。槽孔、歧义或未查项另核受控资料。
- **模型实际相交吗**：同一结果的 `bodyPairs` 只查有轴向交叠的杆与宿主。`overlap` 给两实体交集的 `volumeMm3`、质心和包围盒，不把体积分摊给 `candidateLayers`。`threadEngagement` 是实体对啮合证据，缺失不排除螺纹。重叠可能来自简化螺纹；不凭 `intent` 判定装错。`noOverlapReported` 表示引擎阈值下未报重叠，不说明有间隙；`unchecked` 或空列表不证明无干涉。返回 `preparing` 时等通知，用原参数取回，不轮询。
- **长度防错**：查 `bodyPairs[i].joint.length`。`nominalLengthMm` 来自可比的生产 BOM 规格；`underHeadLengthMm` 是头下到杆端的实长，不能用直杆圆柱段 `cylindricalSpanMm` 替代。`reviewLength`、`reviewDiameter`、同物料行的 `mixedProfileCandidate` 只提示差异，先核公差、倒角和选型。`blindFloor.gapMm` 是沿装入方向到已核实平底的距离，零附近或负值复查顶底；正值不证明满足工艺余量。没有相交杆段的孔层不在实体对中，不能据此排除漏装或过短。
- **夹持与旋合**：`bodyPairs[i].joint.support` 的 `supportedSpanMm` 是头下到指定界面的支承跨度，`shaftInHostMm` 是直杆圆柱段在该层内的投影长度，不是螺纹长度。只有承接件另有依据才看 `clampThicknessMm`；不能用 `gripMm` 代替，也不证明预紧。`effectiveEngagementMm` 是模型明确给出的这对内外螺纹最长旋合段，不逐层分摊，`null` 不是 0。查到旋合下限时用 `process_engagement({fitId,pairIndex:i,path,sha256,member,sheet,cell})` 核对；独立 XLSX 不传 `member`。换组后用目标组重新取得 `fitId`。`comparison` 只比较模型有效旋合。`feasibility` 分标称和模型检查乐观上限；`insufficient` 表示即使全段有牙也不够，`notExcluded` 不能报达标。`receivingLayer` 只针对该层。沿 `reviewLocations` 的页、物料行和图位复核，附实例路径与孔层，另核版本、工位和标准适用性，不作放行结论。
- **形状与尺寸**：把命中的 `hit.body` 场景全名给 `cad_topology({body,kind:"cylinders"})` 看轴、半径，或用 `faces`、`edges` 分页查面、边。要核对实例上的孔和沉孔时用 `cad_holes({occurrence})`；要核对两件是否干涉或最小间距时用 `cad_clearance({occurrences:[...],against:[...],clearance:毫米})`，结果只是几何，不是工艺公差；只给 `against` 时核对它与装配中其他实体，这时不配 `nearest`。也可直接给实例路径 `cad_topology({occurrence,kind:"cylinders"})`，回复的 `occurrence` 是实际量到的实例，对准子装配时只落到其中一个下级件，要量哪件就给它的末级路径；多实体零件只量到回复 `body` 那一个实体。`radius` 是半径；`extent` 两端之差只是该圆柱面的轴向跨度，倒角、头部不在内，整件长度用 `faces` 找两端面再 `cad_measure` 量距离。斜放零件的包围盒不等于长度。重复实例共用定义名，不能用组件名代替 `hit.body`。用 `cad_measure({items:[{body,type:"face",index}]})` 测量，支持一到两个面或边（`type:"edge"`）；照抄同一实体上的 `index`。最近距离与轴线距离不同，圆柱面不一定是孔。写工程依据时引用原件摘要和实例路径，不从几何猜公差、力矩、安装顺序或其他工艺要求。
- **哪张图更清楚**：按下文选视图，先 `cad_preview({purpose,focus,intent,...})` 试拍，不传 `pageId`、`slot` 或 `cell`。可换观察方向、显隐和剖切比较，或配合 `direction` / `viewDirection` 指定 `framing:{target:[x,y,z],distance:毫米}`，正交视口高度为距离的 0.8 倍。拿不准从哪边看时，一次传 `directions:["isometric","front","top","right"]` 或 `viewDirections:[[x,y,z],...]`（2 到 4 个）得到带 A/B/C/D 标记的对照页，返回的 `views[]` 各有相机、`anchors`、`focus`、`findings`、`composition` 和 `reuse`，`best` 只从全部焦点有唯一同路径画内命中的非空视图中推荐；为 null 时不要默认第一张。`risks` 区分遮挡、未证实、可能裁切、焦点过小和空图。`retake` 非空时可作为下一次 `cad_preview` 参数，先核对建议是否会去掉必要参照；收到新图再与原图比较，不能把参数当成复拍结果。看实际相机、`anchors`、焦点 `surfaceHit`、`findings`、`composition` 和返回的图片。`composition.focusShare` 是焦点件可见部分占画面的比例，`visibleFocus / focusCount` 是命中点可见的焦点件数；焦点项里的 `blockedBy` 列出挡在前面的可见实例，可据此隐藏遮挡件或换方向。低于约 5% 或焦点件被遮挡时换局部取景、减少无关 `context`、隐藏遮挡件或改从另一侧看。没有 `surfaceHit` 仅代表未证实；`manualImageReviewRequired` 为真时只能核几何，不能宣称图片已目检。选好后将 `reuse` 补上图位作为 `render.order`，仍须遵守以下工序选件规则。试拍不入书，不算指认；正式图位宽高比可能不同，挂图后重新核对。

### 零件装入方向

主 Agent 用 `cad_insertion_path({graphId,queueIndex:0})` 从含非紧固件的装配图自动选一处，默认检查整机邻件。按 `nextQueueIndex` 继续，空值表示末项。只缓存最近一次结果，每次先将所需 `pathId` 带入草稿。`conditionalOrder` 只在所列组合及方向下成立，`unresolved` 不是顺序通过。不得合并不同备选方案的先后关系。手选时用 `graphId`、`cad_route_draft` 的 `interfaceId` 和 `partInterface.site` 替代队列调用。检查 `participants` 是否包含关心的零件。`exitDirection` 是从就位姿态向外试移的方向，反向才是装入方向。先核 `baseline`，已有重叠不作为后装依据。`firstWitness` 只证明该采样姿态有实体重叠，不是首次接触距离。未命中、内点不足、未纳入的邻件和采样间隔均待核。加 `includeWorld:true` 在相同行程内筛选整机邻件。对照 `world.neighbors` 的送检点次、`world.pairs` 的见证和 `world.plans` 的共同试移件。预装时内部不相对移动，仍须核对 `internalOverlap` 和 `internalUnchecked`。按装入方向看 `installAfterCandidates`，仅在固定件已经就位且选用该方向直入时，复核后装或改道。保留 `review` 和 `insufficientSamples`，不能从包围盒筛选推断阻挡。用最新范围的同一 `pathId` 调 `cad_route_draft` 带入 Excel，不直接调整工序。

### 整机装配顺序

主 Agent 用 `cad_assembly_sequence({graphId})` 批量检查全机零件并求解顺序，`graphId` 取自 `cad_assembly_graph({includeParts:true})`。大装配首次运行可能超过二十分钟，收到通知后用相同参数取回，按 `next` 传 `offset`，只合并同一 `sequenceId`。先看 `summary`：`lockedParts` 是所查方向拆不开的零件，`partsBelowLineTarget` 是依据较弱的零件，`unassignedInstances` 未排入顺序。

按 `step` 读 `sequenceStep`。`insertionDirection` 是装入方向，可用作爆炸图或箭头方向的候选；`mustPrecede` 只在该方向下成立。`unplacedBlockers` 不为零时，该方向还有未参与求解的紧固件，须另核。`placeAssembly` 先完成 `subassembly` 内的步骤再整体装入。`access` 不是 `axisOnly` 的紧固步骤，核对是否会被后装件遮住。`prefit` 是就位后够不着、须先装到零件上的紧固件；其他步骤带 `coveredBy` 时，所列零件已在位并遮住紧固件，按这个时点够不着，须改时点或另核。`unsampled` 的零件没取到检查线，不判断先后，以它们为宿主的紧固步骤列在其后待核。检查线会漏掉很窄的阻挡，相邻件的先后结合装配图核对。`narrowContacts` 列出装入时要越过的在位件：阻挡带不宽于 0.2 mm，多为密封圈、压配或擦边，按 `sequenceContact` 核对配合要求，不当作无阻挡。`routeIssues` 要回查两端工序登记。结果只作几何候选，与工艺原格或工程师要求不一致时以后者为准，用 `sequenceId` 调 `cad_route_draft` 导出，不直接改工序。

`locked` 中有按未变形形状建模的热缩套管、密封圈、塞子时，用 `cad_deformable({graphId,occurrences,reason})` 请工程师确认，一次只提同一类。只提有名称或物料依据的软性件和压缩件，不能为了解开锁死而提硬零件。发卡后结束这一轮，工程师答复后重新调用 `cad_assembly_sequence`。涉及已确认零件的 `sequenceContact` 带 `deformable`，重叠按 1 mm 上限越过，仍须核对压缩量和装入方法；带 `expansionMm` 的是套管沿自身轴线套入，数值为内孔半径须增加的量，核对热缩前的内径是否够大。工程师要改正答复时传 `recheck:true`。

### 全机装配依赖图

核对非紧固件时用 `cad_assembly_graph({includeParts:true})`，每页保持该参数。`partInterface` 的 `localFaceContact` 是同一孔口四个位置双侧端面法向相反；`coaxialNesting` 是同截面外圆件 a 和孔件 b 的四向侧壁证据。`intermediate` 给出两圈之间命中的实例，按实际路径一起看图。`partial` 或 `incomplete` 不排除夹层；半径差不能当最小间隙。没有孔口或同轴圆柱证据的对象不在本次范围。

`cad_assembly_graph({})` 基于全机装配组与无工具尺寸的轴线检查。按 `next` 传 `offset` 续查，只合并同一 `graphId`，变化后从头取。`group` 行给出宿主、成员、依据和覆盖情况；`precedence` 是动作先后候选。`placeBeforeTighten` 表示被装件就位后再紧固该根杆件，`tightenBeforeInstall` 表示沿当前方向直入时宜先紧固该位置、再安装遮挡件。相关组号不是整组顺序。`review` 命中不直接产生依赖。

`routeStatus` 只检查当前可读的直接分料登记。`inverted` 回查两端工序及实例，`sameOperation` 核实页内步骤，`conflict` 先处理登记冲突，`unresolved` 补工序证据；`inOrder` 只表示登记顺序相符。动作环 `actionCycle` 与工序环 `operationCycle` 分开处理。使用 `assembly_materials`、`cad_tool_access`、`process_tightening` 确认实际安装及复紧时点。未发现环不等于可装，不调整已批准路线。

### 装配依赖与工具空间

对 `headSide` 组用 `cad_tool_access({inspectionId,groupId,strategy})` 从杆头外界向外查遮挡。保持与编号图同一策略，按返回 `next` 传 `offset` 续查。单颗用 `occurrence` 指定本组杆件完整路径。只查一个位置不能代表全组。

无工具尺寸时只查轴线。用 `process_search`、`process_evidence` 找到直接写明外径与检查长度的可见原格后，按 `tool:{path,member?,sha256,sheet,cell}` 传入。只接受如“工具外径=8 mm，检查长度=50 mm”的明确毫米值。不要将螺钉公称直径、头径或参考示例值当成工具尺寸。

`dependencies` 是本页先紧固、后装遮挡件的候选。`relatedHostGroups` 是遮挡件作为宿主出现的组号，不证明其投料工序。回看 `cad_assembly_groups`、`assembly_materials` 和过程资料，核实当时是否已安装、是否可拆、是否有另一接近方向。宿主、同组和无路径实体仅复核。未命中、跳过、视图隐藏都不能证明电批能通过。不得用这些候选自动改工序顺序。

### 紧固路线和阶段核对

`strategy` 省略时为 `centerOut`。工程师要求比较交叉方案时，可选 `crossBalanced`。每个圈带最多 8 颗，半径跨度上限取全组最大半径的 2.5%，在带内优先选与上一颗夹角最大的点。`band` 是径向分带，`oppositePrevious` 表示夹角超过 90°；第一个点或中心点没有可比方向。圈带不是装配分区或工艺阶段，交叉次数不是夹紧力、应力或变形的验证结果。

用 `process_tightening({inspectionId,groupId,strategy,stages})` 逐阶段查原格，策略须与出图一致。每条传 `stage`（`initial` 初紧、`final` 终紧、`retighten` 复紧）、`path`、`sha256`、`sheet`、`cell`，ZIP 另传 `member`。只传确有依据的阶段。逐条回看原格和相邻条件；`torque` 只是候选，`issue` 非空时保留待核，缺阶段不能补数。若原文只规定中心向外，交叉策略须另列建议，不能说是标准原定顺序。`crossOrderUnverified` 表示所选路线不能证明符合原格的交叉要求，不使用该阶段力矩。

主 Agent 根据工程师要求或 `process_evidence` 的原格，先核对本次紧固的对象、工序和阶段。只需要位置时用 `cad_group_views`。需要中心向外的建议时，对 `headSide` 组调用 `cad_tightening_route({inspectionId,groupId})`，再用原参数加 `page:next` 续取。返回 `steps` 中的 `number` 是组内全局序号，`occurrence` 是杆件路径，`pixel` 是本张图上的孔心投影。按编号合并所有图页，核对 1 到 `total` 无重复或缺号；不能按图页先后施工。分图仅为排版，邻近未编号的孔可能在其他图页或其他组。

中心取该组孔心投影包围框中心，不是零件质心。半径按 0.001 mm 取整后等距时按实例路径排序。编号图只表达单组、单遍的几何草稿；不得据此认定标准规定了具体编号、交叉次序、紧固遍数或扭矩。核查同一被装件的其他组、争用件和未定位件，未确认时不得称为整件路线。

## 先定工序、物料和实例

1. 从 `project` 定位路线工序，再用 `page` 读取该工序的 `pageId`、`operationId`、已有配图。相邻工序同名不等于同一页。
2. 在受控资料导入的项目中，先用 `draft_operation` 写本工序有依据的分料，再用 `render_targets({pageId})` 读**这页**的 `version`、`slots` 和 `materials`，列表有 `next` 时按它续查。`stepAvailable: false` 或只有历史成品时，不把实例清单/历史配图当作能重出的 STEP。
3. 物料的 `occurrences` 是已登记的实例路径；为空而有 `candidateCount` 时，用 `render_targets({pageId, materialSeq})` 查这条物料所在 BOM 行的 STEP 候选。候选的 `basis` 比排名有用：`exactDrawing`（完整图号）、`controlledAlias`（受控别名）和 `engineerConfirmed`（工程师确认）能支持身份；`nameOnly`、`partialDrawing`（图号缺版次或版次不同）、`similarText`（写法、尺寸相近）都要工程师复核；`contested` 为真说明这个实例也是别的 BOM 行的候选。可靠实例数、本工序分配件数和整机件数须一致。名称相同、图号缺版次、候选排在第一、待核项已回答，均不等于已选中正确实例。比如同一图号的支架在左右两侧各有一件，本工序只装一件：不能因为左件排在第一就画左件。身份对得上、只是要从多件里挑本工序那几件时，按装配关系核实后用 `write_page` 写成该物料的 `occurrences` 草稿，理由里分开实测与推测；子 Agent 交回主 Agent。身份对不上的按 `bom-allocation` 的「对不上就停下」请工程师复核，先做其他有把握的工序，不随意填 `focus`。

- `proposedCount` 表示有 Agent 关联草稿，读 `render_targets({pageId,materialSeq})` 的 `materialProposal` 核查理由。草稿行仍是 `needsReview`，`write_page` 不接受它的实例：先请工程师在「项目设置 → 资料」复核，`matchState` 变为 `confirmed` 后再指认本页 `occurrences` 和出图；关联草稿不能用 `ask({cadSelection})` 点选。计长、分摊材料不按实例计件。
- `matched` 或 `confirmed` 的物料有多个可靠实体候选，图中只突出一件而未登记精确实例时，先调用 `ask({cadSelection:{pageId, materialSeq}})`。选项由 Studio 根据归档产生，不填 `question`、`options` 或 `findings`；只指认本图的焦点，不改变本工序用量。答复后重读 `render_targets({pageId, materialSeq})`，用 `cadSelection.occurrence` 的同一路径出图。“其他”或“先跳过”不是选件。全量分配且图中确实突出该物料全部实例、也不隐藏任何焦点时可直接画；不确定的部分多件组合交工程师在工序页指认。

## 再选视图和图位

| 操作员的问题 | 视图与图位 |
|---|---|
| 装在哪里？ | `localAssembly`。`focus` 填本工序装入件已核实的实例，`context` 只放辨认安装位置所需的底板、腔体等已知实例。取景只取焦点件和装入位置周围一块，参照件露出相邻部分即可。 |
| 什么外形、缺口朝哪？ | 单件或预制件可用无 `context` 的 `localAssembly` 放大；方向确有受控依据时可用 `foolproof`。 |
| 怎么装进去、先后怎么叠？ | 装好后看不出装配关系时（螺钉穿过垫片、密封圈压进槽、插针插进连接器）加 `explode`。 |
| 装在里面看不到？ | 隐藏盖板（`hidden`）后仍看不到的孔内件、内部台阶、压入深度加 `section`。能靠 `hidden` 看清的不用剖视图。 |
| 哪一孔或哪条接线？ | 受控资料能区分孔位或端点才选 `perHole` 或 `wiring`。看起来像某个孔/端子不是依据。 |
| 只检查成品外观？ | 确需全貌才用 `overview`。没有三维对象的清洗、烘烤、测试等工序，不用整机图凑数。 |

- 先按 `slots[].slot` 看对应的版式范围 `range`、已有图 `image`，`draft` 为真是还没确认的草稿图。只有一格时优先回答本工序最容易出错的问题；有两格且确有两种意图时，分别放定位与局部细节。焦点件分散在几处，或一个预制件、组件要分几部分看清时，用 `cell` 把一个图位分成 2 到 4 格，每格出一张局部图，各自填 `focus`、`context` 和 `intent`；分格不能与 `side: both` 同用。新图替换它覆盖到的旧图（整个图位换成分格或反过来），已有分格列在 `slots[].cells`。`slot` 从 0 起，`side: both` 还占用紧接的下一格。图位已有配图且无遮挡、无错误时不重复排队；不挪用别的工序、别的图位作替身。
- 每张图要在成品里看得清。需要保留总览又要放大局部、图位已经用完时，在 `render.order` 设置 `figurePage: 2`（后续为 3、4 等），复用同工序版式里的 `slot`。不覆盖首页，也不新建工序。`render_targets` 返回已有 `figurePages`；查续页具体图位或重出时，同时传相同 `figurePage`、`slot` 和可选 `cell`。不填 `figurePage` 与填 1 一样。
- 用 `render` 指定 `pageId`，在 `order` 中填 `purpose`、`slot`、`side`、`intent` 和 `focus`。`focus[].occurrence` 抄 `occurrences` 或候选的 `occurrence`，不拼路径，不拿 `label` 当实例路径；`focus[].label` 写件名或位置编号，不带序号前缀。图位放不下全部标注框时，Studio 把同名焦点件合成一个标注并注明件数，每件的锚点照常保留。`context`、`hidden` 只用已核实的实例路径，不以隐藏目标件或补画不存在的件处理遮挡。
- 爆炸图：`focus` 填装入件，`context` 填被装入的腔体或基座。不填 `explode.direction` 时沿「参照件中心 → 焦点件中心」移开；装入方向不是这个方向时，按世界坐标给出 `explode.direction`。`distance` 一般不填。焦点件只在出图时临时移开，出图后复原，不改模型。
- 剖视图的 `origin` 取在目标位置，`normal` 指向要剖掉的一侧。`side` 只能填 `front`。要看封口时从被剖去的一侧观察，显式指定的视线不会自动翻面。
- 工程师要求按原选择重出时，用 `render_targets({pageId, slot})`（续页加 `figurePage`，分格加 `cell`）读该图位已保存的实例、角色和方向，`selectors` 有 `next` 时按它续查。`materialEvidence` 是按当前本页 BOM 的对照，不是历史绑定；`cad` 为空就没有可复用的 CAD 配方。遇到原件变更、证据不明或空的 `intent`，先请工程师核对。
- 同一工序、同一张图纸的同一图位还在排队时，旧作业会被新排的替代。已被手动取消或替代的作业、缺模型的失败，不原样循环重排。

- 用户要看**某一个已确定的重复实例**时，先核对安装方位等依据，再只把该实例放进 `focus`。这是取景范围，不改变分料或整机用量。仍缺身份依据或工序分配不确定时停下问。
- 需要干净零件外形时，局部图用 `style: "whiteModel"`；只看该件就不传 `context`，确需定位时才加参照，这时焦点件仍着色。固定视图用 `direction: "isometric"|"front"|"top"|"right"`，均按导入 STEP 全局坐标；`side: "back"` 取相反方向（俯视相反是仰视）。固定机位若遮挡不自动换角度；改选另一视图、减少无关参照或明确待核。没有指定角度则沿用自动避挡。

- 用 `viewDirection` 给出从相机指向目标的 STEP 世界坐标非零方向，Z 轴向上。只用于正面，不与 `direction` 同用。可配合 `section` 固定剖视角度。

## 提交后验图

- `render` 返回 `jobId` 仅表示排队。收完成通知，或用 `render_status` 看该作业：`failed` 记录原因；`done` 时结果会带 `findings` 和该作业挂上的图位 `panels`，模型能读图时图片也随 `render_status` 返回。先看实际图片，再决定是否需要重出。
- 用 `view_image` 或 `render_status` 返回的图片判断能否辨认目标件、定位参照、方向和遮挡；图上的小零件、标注落点或锚点看不清时，给 `view_image` 加 `crop:{x,y,width,height}`（原图像素，可配合 `render_targets` 返回的 `resolution` 和 `pixel`）裁剪放大后再判断。文件名或成功通知不是目检。模型不能读图时标记「待人工核图」。底图与工作簿里的可编辑标注分开，标注命中、指针和最终落位结合出图发现及生成后 `review` 核对；不要从位图推算孔轴、公差或力矩。
- 成图标准：一张图只回答一个操作问题；焦点件占画面足够大、不被裁断；背景参照只保留辨认位置所需的相邻部分；零件朝向一眼能看出；装在里面看不到的用 `hidden` 或 `section`，叠装关系看不清的用 `explode`。出图结果出现「截图几乎是纯色」或「焦点件可见部分约占画面…」时：空图就重出；焦点件太小就换局部视图、去掉多余的 `context`，把图位分格逐处放大，或在另一图位加放大细节图。若 STEP 中确实缺少某件实体，在汇报中如实说明，不用无关零件冒充。
- 汇报 **工序 / 页和图位 / BOM 行与实例依据 / 此图表达什么 / 已核还是待核**。证据缺失、指针未命中或装反风险看不清时，交代具体阻塞，不宣称可投产。出好的图挂到页上是待确认的草稿，确认或撤回、署名、放行只归工程师。
