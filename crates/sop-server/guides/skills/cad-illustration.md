# 技能：给工序配 SolidCraft 白模图（cad-illustration）

给操作员看的不是零件目录。先用一句话写清这道工序的图要回答什么，例如「支架装在底板哪一侧，缺口朝哪里」。一张图只承担一个这样的任务。

## 工序装配双图

看安装位置和配合关系时，优先用 `cad_assembly_views`。定位图保留腔体、基座或方向参照，`focus` 只放本工序装的实例，`context` 放腔体或基座和紧固件参照。`detail` 从同一批焦点选出一处安装组，`detailContext` 补局部紧固件或相邻件。不能用孤立零件代替配合图。两个视角分别用 `direction` / `detailDirection`，或分别改用 `viewDirection` / `detailViewDirection`，从开口侧和侧向核对。

- 已分料的工序先用 `assembly_materials({pageId})` 查每项物料的 `qtyPage`、`qtyProduct`、`bomRow`、`drawingNo`、`specification`、`occurrences`、`reliable`、`weak`、`contested`、`weakTotal`、`contestedTotal`、`designationDraft`、`cadSelection` 和 `reason`。`status` 为 `needsDesignation`，或 `reason` 为 `onlyWeakCandidates`、`noCandidates`、`tooFewReliableInstances` 等时按 `bom-allocation` 调查：必要时先用 `propose_material` 关联未匹配实例，再用 `write_page` 把本页实例写进该物料的 `occurrences` 草稿；不因实例未定停下出图。候选多于分料时，对照工序原文、前序用料、相邻件位姿和实测接触关系；不能按候选顺序截取。
- 指认齐本工序实例后按这个顺序出图：用已指认或可靠的实例调用 `cad_assembly_views` 试拍，用 `view_image({artifactSha256})` 逐张核对颜色分组、遮挡和小零件；不满意按该图返回的 `retake` 重拍，确认后把每张图的 `reuse` 补上 `slot`（或 `cell`）调用 `render` 正式出图，再用 `render_status` 和 `view_image` 核对。局部配合图一组一张：一次 `detail` 选一组安装组；多组分别试拍，或在 `render` 里用 `cell` 分格排入同一图位。
- 两图沿用同一实例标签。强调色的 `label` 可明确给出 `1:名称`（黄）、`2:名称`（红）、`3:名称`（绿）。各物料按组用同一前缀；白模是环境参照。共享定义无法区分时看 `findings` 和真实图片，不按颜色认件或计数。
- 在 `views` 中分别核对 `location` 的基准和安装位、`detail` 的搭接轮廓和朝向。定位图中小零件用局部图补充，不能为放大目标丢掉定位参照。焦点互相遮挡时保留配合的双方，换侧向观察；用 `view_image({artifactSha256})` 可回看其中一张。`surfaceHit` 只说明命中，不证明整件可见。图像不能证明夹紧力、尺寸或工步顺序。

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

按问题选择工具，查询和试拍不需要先写分料，也不要求工程师打开查看器。这些几何与试拍工具都读项目归档的 STEP：`render_targets` 的 `stepAvailable` 为 false 或只有实例清单时它们被拒，如实说明缺三维原件，不从名称或历史配图推断几何。首次打开大模型返回 `status: preparing` 时没有查询结果，先做其他独立工作或结束本段，主 Agent 收到就绪通知后再按需重试，不轮询。只组合相同 `stepSha256` 的证据，换源后重新定位。

- **在哪里**：`cad_tree({query})` 查完整装配树，`parent` 限定直接子级；查整个装配改用 `subtree`（含自身），可加 `bodiesOnly:true` 只列直属有实体的路径。`depth` 从顶层 1 起算，`subtreeOccurrenceCount` 和 `subtreeBodyCount` 含自身和全部后代，不随筛选变化。按 `next` 续传 `offset`。从拾取结果用 `bom({occurrence})` 反查当前路径的物料依据。从树或 BOM 抄完整 `occurrence` 给 `cad_properties`，比较 `bounds` 和 `placement.world`（世界坐标，毫米）。包围盒只用于定位，不能证明贴合、朝向正确或领料顺序。
- **被什么挡住**：`cad_pick({origin, direction})` 用世界坐标射线查原始装配第一处命中，返回最近命中，未命中为空。射线起点 `origin` 取在实体之外、朝着要查的位置：用 `cad_properties` 的 `bounds` 定位目标，沿探测方向的反方向退到装配外；也可用确认位于装配外的预览 `camera.eye`。核对 `hit.occurrence`，命中的是遮挡件时换探测方向或把遮挡件放入试拍的 `hidden`。要量装在内部的零件，加上它的完整路径 `cad_pick({origin,direction,occurrence})`：返回这条视线上该实例（含下级）的第一处命中和挡在它前面的 `blockedBy`；`hit` 为空说明这条视线没穿过它，按 `bounds` 中心重新瞄准，或只给 `cad_pick({occurrence})` 由 Studio 对准。试拍不会改变下一次射线查询；单条射线未命中不代表零件不存在。
- **形状与尺寸**：把命中的 `hit.body` 场景全名给 `cad_topology({body,kind:"cylinders"})` 看轴、半径，或用 `faces`、`edges` 分页查面、边。要核对实例上的孔和沉孔时用 `cad_holes({occurrence})`；要核对两件是否干涉或最小间距时用 `cad_clearance({occurrences:[...],against:[...],clearance:毫米})`，结果只是几何，不是工艺公差；只给 `against` 时核对它与装配中其他实体，这时不配 `nearest`。也可直接给实例路径 `cad_topology({occurrence,kind:"cylinders"})`，回复的 `occurrence` 是实际量到的实例，对准子装配时只落到其中一个下级件，要量哪件就给它的末级路径；多实体零件只量到回复 `body` 那一个实体。`radius` 是半径；`extent` 两端之差只是该圆柱面的轴向跨度，倒角、头部不在内，整件长度用 `faces` 找两端面再 `cad_measure` 量距离。斜放零件的包围盒不等于长度。重复实例共用定义名，不能用组件名代替 `hit.body`。用 `cad_measure({items:[{body,type:"face",index}]})` 测量，支持一到两个面或边（`type:"edge"`）；照抄同一实体上的 `index`。最近距离与轴线距离不同，圆柱面不一定是孔。写工程依据时引用原件摘要和实例路径，不从几何猜公差、力矩、安装顺序或其他工艺要求。
- **哪张图更清楚**：按下文选视图，先 `cad_preview({purpose,focus,intent,...})` 试拍，不传 `pageId`、`slot` 或 `cell`。可换观察方向、显隐和剖切比较，或配合 `direction` / `viewDirection` 指定 `framing:{target:[x,y,z],distance:毫米}`，正交视口高度为距离的 0.8 倍。拿不准从哪边看时，一次传 `directions:["isometric","front","top","right"]` 或 `viewDirections:[[x,y,z],...]`（2 到 4 个）得到带 A/B/C/D 标记的对照页，返回的 `views[]` 各有相机、`anchors`、`focus`、`findings`、`composition` 和 `reuse`，`best` 只从全部焦点有唯一同路径画内命中的非空视图中推荐；为 null 时不要默认第一张。`risks` 区分遮挡、未证实、可能裁切、焦点过小和空图。`retake` 非空时可作为下一次 `cad_preview` 参数，先核对建议是否会去掉必要参照；收到新图再与原图比较，不能把参数当成复拍结果。看实际相机、`anchors`、焦点 `surfaceHit`、`findings`、`composition` 和返回的图片。`composition.focusShare` 是焦点件可见部分占画面的比例，`visibleFocus / focusCount` 是命中点可见的焦点件数；焦点项里的 `blockedBy` 列出挡在前面的可见实例，可据此隐藏遮挡件或换方向。低于约 5% 或焦点件被遮挡时换局部取景、减少无关 `context`、隐藏遮挡件或改从另一侧看。没有 `surfaceHit` 仅代表未证实；`manualImageReviewRequired` 为真时只能核几何，不能宣称图片已目检。选好后将 `reuse` 补上图位作为 `render.order`，仍须遵守以下工序选件规则。试拍不入书，不算指认；正式图位宽高比可能不同，挂图后重新核对。

## 先定工序、物料和实例

1. 从 `project` 定位路线工序，再用 `page` 读取该工序的 `pageId`、`operationId`、已有配图。相邻工序同名不等于同一页。
2. 在受控资料导入的项目中，先用 `draft_operation` 写本工序有依据的分料，再用 `render_targets({pageId})` 读**这页**的 `version`、`slots` 和 `materials`，列表有 `next` 时按它续查。`stepAvailable: false` 或只有历史成品时，不把实例清单/历史配图当作能重出的 STEP。
3. 物料的 `occurrences` 是已登记的实例路径；为空而有 `candidateCount` 时，用 `render_targets({pageId, materialSeq})` 查这条物料所在 BOM 行的 STEP 候选。候选的 `basis` 比排名有用：`exactDrawing`（完整图号）和 `controlledAlias`（受控别名）能支持身份；`nameOnly`、`partialDrawing`（图号缺版次）要核实；`contested` 为真说明这个实例也是别的 BOM 行的候选。可靠实例数、本工序分配件数和整机件数须一致。名称相同、图号缺版次、候选排在第一、待核项已回答，均不等于已选中正确实例。比如同一图号的支架在左右两侧各有一件，本工序只装一件：不能因为左件排在第一就画左件。按 `bom-allocation` 的「没对上的物料」调查后用 `write_page` 把实例指认写成该物料的 `occurrences` 草稿，理由里分开实测与推测；子 Agent 交回主 Agent。仍不能确定且影响出图时列入待工程师裁定，先做其他有把握的工序，不随意填 `focus`。

- `proposedCount` 表示有 Agent 关联草稿，读 `render_targets({pageId,materialSeq})` 的 `materialProposal` 核查理由。用于计件分料的出图焦点时，先用 `write_page` 指认本页 `occurrences`；没有本页指认时，即使只有一个提议实例，也须 `ask({cadSelection:{pageId,materialSeq}})` 经工程师指认，再回读 `cadSelection.occurrence`；不得直接全选。超过 24 个须先按工序证据缩小范围重提。计长、分摊材料不按实例计件。
- 物料有多个可靠实体候选，图中只突出一件而未登记精确实例时，先调用 `ask({cadSelection:{pageId, materialSeq}})`。选项由 Studio 根据归档产生，不填 `question`、`options` 或 `findings`；只指认本图的焦点，不改变本工序用量。答复后重读 `render_targets({pageId, materialSeq})`，用 `cadSelection.occurrence` 的同一路径出图。“其他”或“先跳过”不是选件。全量分配且图中确实突出该物料全部实例、也不隐藏任何焦点时可直接画；不确定的部分多件组合交工程师在工序页指认。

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
- 用 `render` 指定 `pageId`，在 `order` 中填 `purpose`、`slot`、`side`、`intent` 和 `focus`。`focus[].occurrence` 抄 `occurrences` 或候选的 `occurrence`，不拼路径，不拿 `label` 当实例路径；`focus[].label` 写件名或位置编号，不带序号前缀。图位放不下全部标注框时，Studio 把同名焦点件合成一个标注并注明件数，每件的锚点照常保留。`context`、`hidden` 只用已核实的实例路径，不以隐藏目标件或补画不存在的件处理遮挡。
- 爆炸图：`focus` 填装入件，`context` 填被装入的腔体或基座。不填 `explode.direction` 时沿「参照件中心 → 焦点件中心」移开；装入方向不是这个方向时，按世界坐标给出 `explode.direction`。`distance` 一般不填。焦点件只在出图时临时移开，出图后复原，不改模型。
- 剖视图：`origin` 取在要看的位置上，`normal` 指向要剖掉的一侧；相机从剖掉的一侧看向剖面，标注只落在保留下来的材料上。`side` 只能填 `front`；要看另一侧，把 `normal` 反过来另出一张。
- 工程师要求按原选择重出时，用 `render_targets({pageId, slot})`（分格的图加 `cell`）读该图位已保存的实例、角色和方向，`selectors` 有 `next` 时按它续查。`materialEvidence` 是按当前本页 BOM 的对照，不是历史绑定；`cad` 为空就没有可复用的 CAD 配方。遇到原件变更、证据不明或空的 `intent`，先请工程师核对。
- 同一图位还在排队的旧作业会被新排的替代。已被手动取消或替代的作业、缺模型的失败，不原样循环重排。

- 用户要看**某一个已确定的重复实例**时，先核对安装方位等依据，再只把该实例放进 `focus`。这是取景范围，不改变分料或整机用量。仍缺身份依据或工序分配不确定时停下问。
- 需要干净零件外形时，局部图用 `style: "whiteModel"`；只看该件就不传 `context`，确需定位时才加参照，这时焦点件仍着色。固定视图用 `direction: "isometric"|"front"|"top"|"right"`，均按导入 STEP 全局坐标；`side: "back"` 取相反方向（俯视相反是仰视）。固定机位若遮挡不自动换角度；改选另一视图、减少无关参照或明确待核。没有指定角度则沿用自动避挡。

- 工程师指定任意观察方向时可用 `viewDirection`，用 STEP 世界坐标（Z 轴向上）给出相机指向目标的非零向量。只用于正面，不与固定机位 `direction` 或剖切面 `section` 同用；遮挡时保留指定机位。

## 提交后验图

- `render` 返回 `jobId` 仅表示排队。收完成通知，或用 `render_status` 看该作业：`failed` 记录原因；`done` 时结果会带 `findings` 和该作业挂上的图位 `panels`，模型能读图时图片也随 `render_status` 返回。先看实际图片，再决定是否需要重出。
- 用 `view_image` 或 `render_status` 返回的图片判断能否辨认目标件、定位参照、方向和遮挡；图上的小零件、标注落点或锚点看不清时，给 `view_image` 加 `crop:{x,y,width,height}`（原图像素，可配合 `render_targets` 返回的 `resolution` 和 `pixel`）裁剪放大后再判断。文件名或成功通知不是目检。模型不能读图时标记「待人工核图」。底图与工作簿里的可编辑标注分开，标注命中、指针和最终落位结合出图发现及生成后 `review` 核对；不要从位图推算孔轴、公差或力矩。
- 成图标准：一张图只回答一个操作问题；焦点件占画面足够大、不被裁断；背景参照只保留辨认位置所需的相邻部分；零件朝向一眼能看出；装在里面看不到的用 `hidden` 或 `section`，叠装关系看不清的用 `explode`。出图结果出现「截图几乎是纯色」或「焦点件可见部分约占画面…」时：空图就重出；焦点件太小就换局部视图、去掉多余的 `context`，把图位分格逐处放大，或在另一图位加放大细节图。若 STEP 中确实缺少某件实体，在汇报中如实说明，不用无关零件冒充。
- 汇报 **工序 / 页和图位 / BOM 行与实例依据 / 此图表达什么 / 已核还是待核**。证据缺失、指针未命中或装反风险看不清时，交代具体阻塞，不宣称可投产。出好的图挂到页上是待确认的草稿，确认或撤回、署名、放行只归工程师。
