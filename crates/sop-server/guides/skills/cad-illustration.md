# 技能：给工序配 SolidCraft 白模图（cad-illustration）

给操作员看的不是零件目录。先用一句话写清这道工序的图要回答什么，例如「支架装在底板哪一侧，缺口朝哪里」。一张图只承担一个这样的任务。

## 自主查清几何事实

按问题选择工具，查询和试拍不需要先写分料，也不要求工程师打开查看器。这六件工具都读项目归档的 STEP：`render_targets` 的 `stepAvailable` 为 false 或只有实例清单时它们被拒，如实说明缺三维原件，不从名称或历史配图推断几何。首次打开大模型返回 `status: preparing` 时没有查询结果，先做其他独立工作或结束本段，主 Agent 收到就绪通知后再按需重试，不轮询。只组合相同 `stepSha256` 的证据，换源后重新定位。

- **在哪里**：`cad_tree({query})` 查完整装配树，`parent` 限定直接子级，按 `next` 续传 `offset`。从树或 BOM 抄完整 `occurrence` 给 `cad_properties`，比较 `bounds` 和 `placement.world`（世界坐标，毫米）。包围盒只用于定位，不能证明贴合、朝向正确或领料顺序。
- **被什么挡住**：`cad_pick({origin, direction})` 用世界坐标射线查原始装配第一处命中，返回最近命中，未命中为空。射线起点 `origin` 取在实体之外、朝着要查的位置：用 `cad_properties` 的 `bounds` 定位目标，沿探测方向的反方向退到装配外；也可用确认位于装配外的预览 `camera.eye`。核对 `hit.occurrence`，命中的是遮挡件时换探测方向或把遮挡件放入试拍的 `hidden`。要量装在内部的零件，加上它的完整路径 `cad_pick({origin,direction,occurrence})`：返回这条视线上该实例（含下级）的第一处命中和挡在它前面的 `blockedBy`；`hit` 为空说明这条视线没穿过它，按 `bounds` 中心重新瞄准，或只给 `cad_pick({occurrence})` 由 Studio 对准。试拍不会改变下一次射线查询；单条射线未命中不代表零件不存在。
- **形状与尺寸**：把命中的 `hit.body` 场景全名给 `cad_topology({body,kind:"cylinders"})` 看轴、半径，或用 `faces`、`edges` 分页查面、边。也可直接给实例路径 `cad_topology({occurrence,kind:"cylinders"})`，回复的 `occurrence` 是实际量到的实例，对准子装配时只落到其中一个下级件，要量哪件就给它的末级路径；多实体零件只量到回复 `body` 那一个实体。`radius` 是半径；`extent` 两端之差只是该圆柱面的轴向跨度，倒角、头部不在内，整件长度用 `faces` 找两端面再 `cad_measure` 量距离。斜放零件的包围盒不等于长度。重复实例共用定义名，不能用组件名代替 `hit.body`。用 `cad_measure({items:[{body,type:"face",index}]})` 测量，支持一到两个面或边（`type:"edge"`）；照抄同一实体上的 `index`。最近距离与轴线距离不同，圆柱面不一定是孔。写工程依据时引用原件摘要和实例路径，不从几何猜公差、力矩、安装顺序或其他工艺要求。
- **哪张图更清楚**：按下文选视图，先 `cad_preview({purpose,focus,intent,...})` 试拍，不传 `pageId`、`slot` 或 `cell`。可换观察方向、显隐和剖切比较，或配合 `direction` / `viewDirection` 指定 `framing:{target:[x,y,z],distance:毫米}`，正交视口高度为距离的 0.8 倍。看实际相机、`anchors`、焦点 `surfaceHit`、`findings` 和返回的图片。没有 `surfaceHit` 仅代表未证实；`manualImageReviewRequired` 为真时只能核几何，不能宣称图片已目检。选好后将 `reuse` 补上图位作为 `render.order`，仍须遵守以下工序选件规则。试拍不入书，不算指认；正式图位宽高比可能不同，挂图后重新核对。

## 先定工序、物料和实例

1. 从 `project` 定位路线工序，再用 `page` 读取该工序的 `pageId`、`operationId`、已有配图。相邻工序同名不等于同一页。
2. 在受控资料导入的项目中，先用 `draft_operation` 写本工序有依据的分料，再用 `render_targets({pageId})` 读**这页**的 `version`、`slots` 和 `materials`，列表有 `next` 时按它续查。`stepAvailable: false` 或只有历史成品时，不把实例清单/历史配图当作能重出的 STEP。
3. 物料的 `occurrences` 是已登记的实例路径；为空而有 `candidateCount` 时，用 `render_targets({pageId, materialSeq})` 查这条物料所在 BOM 行的 STEP 候选。候选的 `basis` 比排名有用：`exactDrawing`（完整图号）和 `controlledAlias`（受控别名）能支持身份；`nameOnly`、`partialDrawing`（图号缺版次）要核实；`contested` 为真说明这个实例也是别的 BOM 行的候选。可靠实例数、本工序分配件数和整机件数须一致。名称相同、图号缺版次、候选排在第一、待核项已回答，均不等于已选中正确实例。比如同一图号的支架在左右两侧各有一件，本工序只装一件：不能因为左件排在第一就画左件。把候选和缺的工艺依据交给工程师；子 Agent 交回主 Agent。工程师答复后仍定不下实例时，不凭猜测填 `focus`：交工程师在工序页指认并出图。

- `proposedCount` 表示有 Agent 关联草稿，读 `render_targets({pageId,materialSeq})` 的 `materialProposal` 核查理由。用于计件分料的出图焦点时，即使只有一个提议实例，也须 `ask({cadSelection:{pageId,materialSeq}})` 经工程师指认，再回读 `cadSelection.occurrence`；不得直接全选。超过 24 个须先按工序证据缩小范围重提。计长、分摊材料不按实例计件。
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

- `render` 返回 `jobId` 仅表示排队。收完成通知，或用 `render_status` 看该作业：`failed` 记录原因；`done` 也要读 `findings`。
- 重读本页 `page`，用该图位的 `panels[].image` 调 `view_image`。看到实际图片后再判断是否能辨认目标件、定位参照、方向和遮挡；文件名或成功通知不是目检。模型不能读图时标记「待人工核图」。底图与工作簿里的可编辑标注分开，标注命中、指针和最终落位结合出图发现及生成后 `review` 核对；不要从位图推算孔轴、公差或力矩。
- `render_status` 里有「截图几乎是纯色」或「焦点件可见部分约占画面…」的待核项时，先用 `view_image` 看图：空图就重出；焦点件太小就换局部视图、去掉多余的 `context`，把图位分格逐处放大，或在另一个图位加放大细节图。若 STEP 中确实缺少某件实体，在汇报中如实说明，不用无关零件冒充。
- 汇报 **工序 / 页和图位 / BOM 行与实例依据 / 此图表达什么 / 已核还是待核**。证据缺失、指针未命中或装反风险看不清时，交代具体阻塞，不宣称可投产。出好的图挂到页上是待确认的草稿，确认或撤回、署名、放行只归工程师。
