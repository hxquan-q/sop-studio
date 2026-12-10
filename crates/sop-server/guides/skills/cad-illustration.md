# 技能：给工序配 SolidCraft 白模图（cad-illustration）

给操作员看的不是零件目录。先用一句话写清这道工序的图要回答什么，例如「支架装在底板哪一侧，缺口朝哪里」。一张图只承担一个这样的任务。

## 先定工序、物料和实例

1. 从 `project` 定位路线工序，再用 `page` 读取该工序的 `pageId`、`operationId`、已有配图。相邻工序同名不等于同一页。
2. 在受控资料导入的项目中，先用 `draft_operation` 写本工序有依据的分料，再用 `render_targets({pageId})` 读**这页**的 `version`、`slots` 和 `materials`，列表从 `offset` 起整段返回。`stepAvailable: false` 或只有历史成品时，不把实例清单/历史配图当作能重出的 STEP。
3. 物料的 `occurrences` 是已登记的实例路径；为空而有 `candidateCount` 时，用 `render_targets({pageId, materialSeq})` 查这条物料所在 BOM 行的 STEP 候选。候选的 `basis` 比排名有用：`exactDrawing`（完整图号）和 `controlledAlias`（受控别名）能支持身份；`nameOnly`、`partialDrawing`（图号缺版次）要核实；`contested` 为真说明这个实例也是别的 BOM 行的候选。可靠实例数、本工序分配件数和整机件数须一致。名称相同、图号缺版次、候选排在第一、待核项已回答，均不等于已选中正确实例。比如同一图号的支架在左右两侧各有一件，本工序只装一件：不能因为左件排在第一就画左件。把候选和缺的工艺依据交给工程师；子 Agent 交回主 Agent。工程师答复后仍定不下实例时，不凭猜测填 `focus`：交工程师在工序页指认并出图。

- 物料有多个可靠实体候选，图中只突出一件而未登记精确实例时，先调用 `ask({cadSelection:{pageId, materialSeq}})`。选项由 Studio 根据归档产生，不填 `question`、`options` 或 `findings`；只指认本图的焦点，不改变本工序用量。答复后重读 `render_targets({pageId, materialSeq})`，用 `cadSelection.occurrence` 的同一路径出图。“其他”或“先跳过”不是选件。全量分配且图中确实突出该物料全部实例、也不隐藏任何焦点时可直接画；不确定的部分多件组合交工程师在工序页指认。

## 再选视图和图位

| 操作员的问题 | 视图与图位 |
|---|---|
| 装在哪里？ | `localAssembly`。`focus` 填本工序装入件已核实的实例，`context` 只放辨认安装位置所需的底板、腔体等已知实例。 |
| 什么外形、缺口朝哪？ | 单件或预制件可用无 `context` 的 `localAssembly` 放大；方向确有受控依据时可用 `foolproof`。 |
| 怎么装进去、先后怎么叠？ | 装好后看不出装配关系时（螺钉穿过垫片、密封圈压进槽、插针插进连接器）加 `explode`。 |
| 装在里面看不到？ | 隐藏盖板（`hidden`）后仍看不到的孔内件、内部台阶、压入深度加 `section`。能靠 `hidden` 看清的不用剖视图。 |
| 哪一孔或哪条接线？ | 受控资料能区分孔位或端点才选 `perHole` 或 `wiring`。看起来像某个孔/端子不是依据。 |
| 只检查成品外观？ | 确需全貌才用 `overview`。没有三维对象的清洗、烘烤、测试等工序，不用整机图凑数。 |

- 先按 `slots[].slot` 看对应的版式范围 `range`、已有图 `image`，`draft` 为真是还没确认的草稿图。只有一格时优先回答本工序最容易出错的问题；有两格且确有两种意图时，分别放定位与局部细节。`slot` 从 0 起，`side: both` 还占用紧接的下一格。图位已有配图且无遮挡、无错误时不重复排队；不挪用别的工序、别的图位作替身。
- 用 `render` 指定 `pageId`，在 `order` 中填 `purpose`、`slot`、`side`、`intent` 和 `focus`。`focus[].occurrence` 抄 `occurrences` 或候选的 `occurrence`，不拼路径，不拿 `label` 当实例路径；`focus[].label` 写件名或位置编号，不带序号前缀。`context`、`hidden` 只用已核实的实例路径，不以隐藏目标件或补画不存在的件处理遮挡。
- 爆炸图：`focus` 填装入件，`context` 填被装入的腔体或基座。不填 `explode.direction` 时沿「参照件中心 → 焦点件中心」移开；装入方向不是这个方向时，按世界坐标给出 `explode.direction`。`distance` 一般不填。焦点件只在出图时临时移开，出图后复原，不改模型。
- 剖视图：`origin` 取在要看的位置上，`normal` 指向要剖掉的一侧；相机从剖掉的一侧看向剖面，标注只落在保留下来的材料上。`side` 只能填 `front`；要看另一侧，把 `normal` 反过来另出一张。
- 工程师要求按原选择重出时，用 `render_targets({pageId, slot})` 读该图位已保存的实例、角色和方向，`selectors` 从 `offset` 起整段返回。`materialEvidence` 是按当前本页 BOM 的对照，不是历史绑定；`cad` 为空就没有可复用的 CAD 配方。遇到原件变更、证据不明或空的 `intent`，先请工程师核对。
- 同一图位还在排队的旧作业会被新排的替代。已被手动取消或替代的作业、缺模型的失败，不原样循环重排。

- 用户要看**某一个已确定的重复实例**时，先核对安装方位等依据，再只把该实例放进 `focus`。这是取景范围，不改变分料或整机用量。仍缺身份依据或工序分配不确定时停下问。
- 需要干净零件外形时，局部图用 `style: "whiteModel"`；只看该件就不传 `context`，确需定位时才加参照。固定视图用 `direction: "isometric"|"front"|"top"|"right"`，均按导入 STEP 全局坐标；`side: "back"` 取相反方向（俯视相反是仰视）。固定机位若遮挡不自动换角度；改选另一视图、减少无关参照或明确待核。没有指定角度则沿用自动避挡。

- 工程师指定任意观察方向时可用 `viewDirection`，用 STEP 世界坐标（Z 轴向上）给出相机指向目标的非零向量。只用于正面，不与固定机位 `direction` 或剖切面 `section` 同用；遮挡时保留指定机位。

## 提交后验图

- `render` 返回 `jobId` 仅表示排队。收完成通知，或用 `render_status` 看该作业：`failed` 记录原因；`done` 也要读 `findings`。
- 重读本页 `page`，用该图位的 `panels[].image` 调 `view_image`。看到实际图片后再判断是否能辨认目标件、定位参照、方向和遮挡；文件名或成功通知不是目检。模型不能读图时标记「待人工核图」。底图与工作簿里的可编辑标注分开，标注命中、指针和最终落位结合出图发现及生成后 `review` 核对；不要从位图推算孔轴、公差或力矩。
- `render_status` 里有「截图几乎是纯色」或「焦点件可见部分约占画面…」的待核项时，先用 `view_image` 看图：空图就重出；焦点件太小就换局部视图、去掉多余的 `context`，或在另一个图位加放大细节图。若 STEP 中确实缺少某件实体，在汇报中如实说明，不用无关零件冒充。
- 汇报 **工序 / 页和图位 / BOM 行与实例依据 / 此图表达什么 / 已核还是待核**。证据缺失、指针未命中或装反风险看不清时，交代具体阻塞，不宣称可投产。出好的图挂到页上是待确认的草稿，确认或撤回、署名、放行只归工程师。
