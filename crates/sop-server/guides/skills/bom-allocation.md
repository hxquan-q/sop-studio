# 技能：BOM 匹配与工序分料（bom-allocation）

先区分三件事：BOM 规定整机用什么，工艺资料说明**在哪道工序用多少**，STEP 说明具体的装配实例。三者不能互相代填。

## 对不上就停下

`bom` 每行的 `matchState` 由 Studio 判定：`matched` 是图号（含版次）或受控别名对上、件数相等、没有争用；`confirmed` 是工程师确认过，且原件和 BOM 行没变。只有这两种能当身份依据。`needsReview` 是有候选但对不上，`differences` 逐项列出 BOM 值和图纸值；`notFound` 是没有候选。

- 遇到 `needsReview`，把 `differences`、候选组件和件数原样告诉工程师，请他在「项目设置 → 资料」确认或否认，等他答复。不替他确认，不改用别的行，不用 `cad_group`、`cad_gallery` 等工具绕过去给这一行出图，也不把候选写进 `occurrences`。其他行照常做。
- 名称、拼音、尺寸、件数相符只是候选理由。调查到的新依据写进 `propose_material` 的理由，这一行仍是 `needsReview`，等工程师复核。工程师否认过的候选不再出现，也不能再提。
- 工程师要看某行零件在哪，用 `cad_bom_views({bomRows})`：只画对得上的行，其余列差异。工程师要看候选长什么样时才用 `cad_bom_views({candidateRow})`。

## 调查未匹配项

- `cad_tree({groupByDefinition:true,unmatchedOnly:true})` 按定义汇总，`cad_tree({definitionId,unmatchedOnly:true})` 展开路径；传 `next` 为下一页 `offset`。同名不等于同定义。`cad_placements({definitionId})` 查该定义**全部**实例（含已匹配，单次最多 1024 条），按世界矩阵相同分组，重复组优先。`count` 是整组数，`occurrences` 是本页路径。同位只报疑点，不自行去重或扣减。
- 从 `bom` 的 `specification`、图号和 `remark` 提取标准、尺寸、头型、牙型、材质与版次。拼音、缩写和数量只帮助找候选；用 `cad-illustration` 的拾取、拓扑和测量核对直径及端面距离，区分名义长度与含头部总长。记录冲突，不把相反偏差抵消，不自行推定公差或等效版次。
- 对照 `sequence`、`parentSequence` 和装配父路径区分整套采购、内部子件、毛坯、加工阶段和替代分支。`bom` 每个候选的 `ancestorCandidate` 是同一行也命中的最近上级路径，`bodyCount` 是直属实体数，`subtreeBodyCount` 是含全部后代的实体数，`isAssembly` 为真表示有子件实体的子装配节点（同样可作为可靠候选和关联/指认目标；父路径与子路径互斥，不能同时指认给两行或两页）。同图号连续嵌套先查最外层独立装配，不能每层都领料。计长先统一单位再对照总长；包装分摊、小数定额、无定额不能取整、归零或擅自当损耗。
- 复合结构或装配件由多个小 BOM 行组成、且在 STEP 里拍平或跨节点分布时，先用 `cad_group({bomRows:[...], exclude:[腔体或大底板路径]})` 按物理接触与对齐孔串一次聚出独立的实例簇 `groups[]`；有父子层级的 BOM 传父行即可默认展开子行。核对 `coverage.missingRows` 与 `extraNeighbors`（接触到但不在目标行里的相邻件或未匹配件），再结合 `cad_topology` / `cad_measure` 核实尺寸后提议，不靠候选顺序凑件。
- 用 `bom({occurrence})` 按完整路径反查主表，`candidates` 只列该实例，`materialProposal` 仍是整行草稿。`contested` 表示其他行有同级或更强证据，即使关键词或分页没列出那一行。名称和规格写法等价仍是 `name` 弱证据，不能抵作图号。查不到关联不代表 STEP 里没有此件。
- 主 Agent 可用 `propose_material({bomRow,stepSha256,occurrences,reason})` 提议有实体的未匹配件或仅本行命中的名称候选；已有完整图号或受控别名候选的行不另提关联草稿。理由列核查过的来源、测量值、差异和未决项。`bom` 的 `materialProposal` 与原始 `candidates` 分开；同一行重提整体替换并使旧选件失效，误关联可用空 `occurrences` 加撤回理由释放该行，再按正确行提议。出现 `materialProposalWarning` 时不能使用先前读过的提案。子 Agent 只交回调查依据。草稿不等于受控别名、分料、工程师裁定或待核结案。

## 工序分料

用 `cad_assembly_groups({})` 查每组被装件候选、紧固件及 `operationCandidates`。按 `next` 翻页；传 `bomRow` 保留包含该行的整组，不能跨筛选重复累计。同一杆跨多个孔段只计一件，附件按独立实例计；目标件和承接件不计入紧固用量。核对 `materials[].occurrences`、状态与 `cad_completeness({bomRow})`，未定位、截断、争用与冲突另核。

工序依据按实际登记路径、目标件已有分料、名称线索分别核对。先用 `assembly_materials` 回查关联页，再用 `process_search`、`process_evidence` 确认对象、阶段和工艺依据。`nameSuffix` 只表示名称尾词相同，须核对双方限定词。名称相似、只有一条路线或只有一个候选都不能确认归属；不要把组内所有件一并追加到已有分料。

1. 用 `project` 确定路线的工序号和页面。路线只有工序名时不要补造工艺参数、投料顺序或数量。`bom` 查 BOM 行（`row`、料号、图号/版次、计量单位、整机用量、备注）。生产物料清单的行 `sheet` 为空；调试物料单、PCBA 等其他物料表的行 `sheet` 为表名，调谐螺杆、胶、标签和包材常在这些表里，没查过就不能说 BOM 里没有。`sheets[].parentRow` 指出该表展开的是生产物料清单哪一行：整件领用那一行（如 PCBA）时不再另列表内子件，按表内子件分料时不再领那一行。`fields` 是表头上方的料号、描述、版本。`import_findings` 查冲突；`occurrences` 只列**未匹配**的 STEP 实例，回答「哪些实例还没对上 BOM」；要看实例在装配里的位置、父子关系或完整清单时用 `cad_tree`，它查的是当前受控 STEP 的全树，不要求先对上 BOM。这些列表按页返回：有 `next` 时以它为 `offset` 续查到 `next` 为空，整机 BOM 通常要读几页；没读完不能说某行不存在或统计全表。
2. 候选的 `basis` 比排名有用：完整图号、受控别名和工程师确认（`confirmed`）可作为身份依据；只有名称或图号缺少版次的要核实。同图号多个实例，并不说明都归本工序。把歧义写成可回答的问题：「哪道工序、哪一行、哪两处可能、受哪条资料约束」。主 Agent 合并调用 `ask`，`findings` 填相应的 BOM 待核项编号；跳过、口头倾向或仍不能解析的实例都不要当成绑定成功。
3. 用 `page` 最新版本调用 `draft_operation`。`kind` 取工具列出的工序类别；`materials` 是**整页物料表**，改一行也要保留其余有效行。BOM 项用 `bomRow` 指明行，其他物料表的行同时照抄 `sheet`，`quantity` 用 `count`、`measured`（含单位）或有依据的 `asNeeded`；`basis.reference` 指向支持**本工序用量**的路线行、受控标准或工程师裁定。不要把分料只写进文字步骤；改了分料就按 `sop-writing` 重写这页步骤，不能只改物料表。
4. 整机数量已知而本工序的分摊未知，不能一键全配或改为「适量」。已装好的组件只作前道成果引用，不再次扣料；确实没有新增投料才用 `noNewMaterial: true`。缺行、计量单位冲突、超配时先解决依据，再写草稿。把本工序确认的物料一次完整提交，即使超过版式单张容量；Studio 生成同工序物料续页。不得因版式行数删减物料或挪到另一道工序。
5. 图文交接：记录「工序编号 / 页 / BOM 行 / 本工序用量与出处」。一行物料并不一定有 CAD 实体；胶、油等耗材不因此漏列或伪造模型。有可视实体时，用 `render_targets` 接到这页的 STEP 实例与图位，按 `cad-illustration` 出图；配图是起草的一部分。

## 没对上的物料

分料后用 `assembly_materials({pageId})` 看每项物料的 `status`、`reason`、`matchState`、`differences`、`reliable`、`weak`、`contested`、`weakTotal`、`contestedTotal`、`designationDraft`、`drawingNo`、`specification` 和 `qtyProduct`。`reliable` 只列 `matched`、`confirmed` 行认定的实例。`weak` 是其余候选（部分图号、仅名称、写法相近，或图号一致但件数不符），`path` 是 STEP 实例名层级，`component` 是实例所属的组件定义名，图号和版次常写在这里；`contested` 是与其他行争用的候选。

- `status` 为 `needsReview`：对照 BOM 图号与 STEP 名称（版次后缀、`-A`、`_Vnnn` 等差异）、规格与几何（`cad_properties` 包围盒、`cad_topology` 半径、`cad_measure` 长度），核对数量与 `qtyProduct` 是否吻合。`reviewRow` 是要复核的 BOM 行；复述的预制件没有自己的 `bomRow`，它的实例仍是某个未对上行的候选，或节点里只装着这样的候选时也停在这里，不能改指上级节点绕过。候选被其他行争用时，用 `contested[].path` 配 `bom({occurrence})` 核对争用行。把 `differences` 和查到的依据告诉工程师，请他复核；确认后这些实例会出现在 `reliable`，再用 `write_page` 把本页实例指认到该物料的 `occurrences`（每行一个，数量等于本工序用量）。
- 紧固件先查 `cad_completeness({})` 的 `inventory.matching`，再传 `{bomRow}`，按同一行和 `next` 翻页。`instance` 列出完整路径、名称规格、实测圆柱和位置；`site.materialLinks` 可反查物料行。`candidate` 仅规格相符；`contested` 查 `otherRows`，`conflict` 或 `review` 查尺寸、头型及组合形式。`matching.deltaVsExpected` 是模型匹配线索数减单机需求，不是短缺定论。不得截取路径凑数，或按圆柱跨度推定全长。
- `allocation.items` 仅列可读工序。`bomLineOnly` 只能确认该页用料行，`registeredOccurrence` 的 `registeredOnThisPage` 才是本次返回路径中的已登记实例；`otherSourceReview` 表示路径另有登记依据。回查 `assembly_materials`，没有分料不能由孔位推断工序。
- `noCandidates`：用 `occurrences` 或 `cad_tree({unmatchedOnly:true, groupByDefinition:true})` 按规格字样（如螺纹规格、长度）和形状找定义；用实例数对照 BOM 整机用量；用 `cad_topology`、`cad_measure` 核尺寸；用 `cad_clearance` 查与本工序主件的接触或最近距离。找到后用 `propose_material` 把整机该行的全部实例提议给这一行，请工程师复核；确认后再在本页用 `write_page` 指认本工序的那几件。
- `status` 为 `needsDesignation`（有几件可选，或页上登记的实例已不是这一行认定的）或 `reason` 为 `tooFewReliableInstances`：候选数与本工序用量不一致时，按装配关系挑（与本页主件接触或成对、位置一致），每件写明依据；可靠候选少于用量时补查 `weak`、`contested` 和未匹配实例，列出差异请工程师复核，不能按候选顺序截取。
- 配对实例：用主件完整路径查 `cad_relations({occurrence,mode:"fasteners"})`。按 `shaftCandidates` 和各孔层的 `occurrence` 复核本页安装组，按 `next` 续查。`identity` 的 `stepProperty`、`componentName` 是称谓线索，`bom` 只列可靠匹配的生产物料行；角色冲突、未知或多候选时回查 `bom`、`cad_topology` 和实测间距。`screwAssembly` 不自动拆成独立垫圈，同一实例的多个轴段、孔层或安装位置不重复计件。孔轴对齐不证明紧固、扭矩或工序归属。
- 理由写法：列出已核实的事实（图号、尺寸、接触关系、数量）和仍是推测的部分，不把推测写成已确认；`write_page` 的出处 `kind` 用 `cad`（实例路径、测量值）与 `bom`（行号）。受控资料互相矛盾时列入待工程师裁定。
