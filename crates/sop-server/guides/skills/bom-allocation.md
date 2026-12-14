# 技能：BOM 匹配与工序分料（bom-allocation）

先区分三件事：BOM 规定整机用什么，工艺资料说明**在哪道工序用多少**，STEP 说明具体的装配实例。三者不能互相代填。

## 调查未匹配项

- `cad_tree({groupByDefinition:true,unmatchedOnly:true})` 按定义汇总，`cad_tree({definitionId,unmatchedOnly:true})` 展开路径；传 `next` 为下一页 `offset`。同名不等于同定义。`cad_placements({definitionId})` 查该定义**全部**实例（含已匹配，单次最多 1024 条），按世界矩阵相同分组，重复组优先。`count` 是整组数，`occurrences` 是本页路径。同位只报疑点，不自行去重或扣减。
- 从 `bom` 的 `specification`、图号和 `remark` 提取标准、尺寸、头型、牙型、材质与版次。拼音、缩写和数量只帮助找候选；用 `cad-illustration` 的拾取、拓扑和测量核对直径及端面距离，区分名义长度与含头部总长。记录冲突，不把相反偏差抵消，不自行推定公差或等效版次。
- 对照 `sequence`、`parentSequence` 和装配父路径区分整套采购、内部子件、毛坯、加工阶段和替代分支。`bom` 每个候选的 `ancestorCandidate` 是同一行也命中的最近上级路径，`bodyCount` 是直属实体数。同图号连续嵌套先查最外层独立装配，不能每层都领料。计长先统一单位再对照总长；包装分摊、小数定额、无定额不能取整、归零或擅自当损耗。
- 主 Agent 可用 `propose_material({bomRow,stepSha256,occurrences,reason})` 把主表行与同一受控 STEP 上未匹配的有实体路径关联为草稿。理由列核查过的来源、测量值、差异和未决项。`bom` 的 `materialProposal` 与原始 `candidates` 分开；同一行重提整体替换并使旧选件失效，误关联可用空 `occurrences` 加撤回理由释放该行，再按正确行提议。出现 `materialProposalWarning` 时不能使用先前读过的提案。子 Agent 只交回调查依据。草稿不等于受控别名、分料、工程师裁定或待核结案。

## 工序分料

1. 用 `project` 确定路线的工序号和页面。路线只有工序名时不要补造工艺参数、投料顺序或数量。`bom` 查 BOM 行（`row`、料号、图号/版次、计量单位、整机用量、备注）。生产物料清单的行 `sheet` 为空；调试物料单、PCBA 等其他物料表的行 `sheet` 为表名，调谐螺杆、胶、标签和包材常在这些表里，没查过就不能说 BOM 里没有。`sheets[].parentRow` 指出该表展开的是生产物料清单哪一行：整件领用那一行（如 PCBA）时不再另列表内子件，按表内子件分料时不再领那一行。`fields` 是表头上方的料号、描述、版本。`import_findings` 查冲突；`occurrences` 只列**未匹配**的 STEP 实例，回答「哪些实例还没对上 BOM」；要看实例在装配里的位置、父子关系或完整清单时用 `cad_tree`，它查的是当前受控 STEP 的全树，不要求先对上 BOM。这些列表按页返回：有 `next` 时以它为 `offset` 续查到 `next` 为空，整机 BOM 通常要读几页；没读完不能说某行不存在或统计全表。
2. 候选的 `basis` 比排名有用：完整图号和受控别名可作为身份依据；只有名称或图号缺少版次的要核实。同图号多个实例，并不说明都归本工序。把歧义写成可回答的问题：「哪道工序、哪一行、哪两处可能、受哪条资料约束」。主 Agent 合并调用 `ask`，`findings` 填相应的 BOM 待核项编号；跳过、口头倾向或仍不能解析的实例都不要当成绑定成功。
3. 用 `page` 最新版本调用 `draft_operation`。`kind` 取工具列出的工序类别；`materials` 是**整页物料表**，改一行也要保留其余有效行。BOM 项用 `bomRow` 指明行，其他物料表的行同时照抄 `sheet`，`quantity` 用 `count`、`measured`（含单位）或有依据的 `asNeeded`；`basis.reference` 指向支持**本工序用量**的路线行、受控标准或工程师裁定。不要把分料只写进文字步骤；改了分料就按 `sop-writing` 重写这页步骤，不能只改物料表。
4. 整机数量已知而本工序的分摊未知，不能一键全配或改为「适量」。已装好的组件只作前道成果引用，不再次扣料；确实没有新增投料才用 `noNewMaterial: true`。缺行、计量单位冲突、超配时先解决依据，再写草稿。
5. 图文交接：记录「工序编号 / 页 / BOM 行 / 本工序用量与出处」。一行物料并不一定有 CAD 实体；胶、油等耗材不因此漏列或伪造模型。有可视实体时，用 `render_targets` 接到这页的 STEP 实例与图位，按 `cad-illustration` 出图；配图是起草的一部分。
