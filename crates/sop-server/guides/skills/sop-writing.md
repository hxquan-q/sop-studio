# 技能：起草操作员能执行的工序页（sop-writing）

从路线里的**这道工序**写起：本工位接收什么，在什么对象上做什么，靠什么可观察特征判断做对了。写到受控证据能支持的程度，缺少关键依据不要以常识补成量产指令。

工作表正文、注意事项和标注面向操作员。工具调用、字段名（如 `noNewMaterial`、`occurrences`）、实例路径和分析过程只写进字段的 `rationale`、`sources` 或给工程师的汇报。工序标准保留可用的文件编号与版次。没有新增投料可直接留空物料表；确有必要说明时写「本工序不新增投料」。

跨工序先后按受控路线和工艺资料核对。若前后两道工序可能对同一批零件执行同一动作，用 `page` 对读前后步骤，用 `assembly_materials` 核对工序归属与实例，再用 `cad_route_draft({graphId,operationId})` 查这道工序相关的装配依赖，最后按 `process_evidence` 回查原格。范围内的同组线索不等于本工序用料；没有证据区分首次安装、补装和复紧时，把具体冲突报给工程师，别给第二次安装改名后写进操作指令。

主 Agent 可用 `cad_route_draft({graphId})` 从 `cad_assembly_graph` 推导草稿。按 `next` 传 `offset` 读完同一 `draftId`。`existing` 原顺序不变；`step` 的层级仅表示候选先后，以 `dependency` 核实具体位置。同层不能推断并行。`hold`、空层级、`deferred` 和 `review` 先复核；名称相同仅建议归属，尾词不分料。按 `material` 的具体路径核对 `bom`，不可用模型数直接调用 `draft_operation`。要分阶段时，`stageSources` 传 `[{groupId,stages}]`，每组 `stages` 沿用 `process_tightening` 的出处格式，翻页保持不变。复紧前核实老化条件及遮挡件是否已经安装。首页传 `export:true` 返回独立 Excel 草稿，不改项目页面。

涉及非紧固件时，先取 `cad_assembly_graph({includeParts:true})`，翻页保持选项。`cad_route_draft` 中的 `partAction` 是按实例对合并的待核动作，按 `interfaceId` 读取 `partInterface`。关联已有就位步骤时优先补对孔、端面贴合或夹层检查，不重复投料。图中轴向不等于插入方向，未核实装入路径、配合要求及工序前提时不写压装或先后指令。

装配组里的目标、承接端和工序都是候选。分阶段紧固时，用 `process_tightening` 逐格核对初紧、终紧、复紧。分别记录前置条件、适用规格、工具、力矩和单位、路线与自检；缺少依据的阶段留待核实，不跨阶段沿用力矩、顺序或重复投料。写紧固要求前按实际对象和工序阶段回查标准原格；需要判断旋合时用 `process_engagement`，不从紧固位置图推导扭矩、顺序或旋合长度。

1. 用 `project`、`page` 确定工序、当前版本及可写字段。先按 `bom-allocation` 将投料写入物料表，再写作业步骤；文字使用对应 BOM/公司库名称。拿前道产出继续加工时说明对象，不重复列为本工序新料。
   物料表里每件新料都要在作业步骤里写到：写料号，或写物料描述里能和本页其他物料区分开的一个词（描述按反斜杠和空格分词，如「M3X10」、图号）。同页有几件螺钉、盖板时只写通称分不出是哪件，Studio 会在复审里报出并退回。物料表改了（加料、减料、换料），同一轮里按新物料表重写这页的作业步骤、自检和备注。
2. 用 `write_page` 把动作和自检/互检分别落到对应字段。每条用「动作 + 对象 + 位置/方向」；检查点写「看哪里、满足什么受控条件」，不只写「按要求装好」或「检查合格」。例：只有路线或工程师明确了方向，才写「将支架缺口朝向底板刻线」并让该页定位图展示刻线；未给方向时列为待确认，不照例子写。
3. 作业步骤、自检、互检、备注、技术要求的 `index` 从 0 起，逐条填正文，不自带序号。完整填写本工序的步骤；超出单张版式容量时由 Studio 生成续页，不为排版另建工序或省略动作。工具表的 `seq` 从 1 起，每行一件「名称 × 数量」，不凭空添加工具。`target` 照抄 `page`，`baseVersion` 取最新版本；冲突先重读。
4. 查工艺标准：`process_standards({})` 返回文件及其 `books`，候选类别 `parameters`、`baseline`、`workInstruction` 分别指参数、基线、作业样例。用 `process_search({path,sha256,member,query:"工位 规格"})` 查同一行，独立 XLSX 不传 `member`。抄原始 `sheet` 和 `cell` 调 `process_evidence` 回看条件及邻行；合并区以左上格为出处，不把同格多个备选参数混用。`process_flow` 只按有明确方向的 `from`、`to` 读图；`unresolved` 不能靠排版猜。用 `next` 续页；ZIP 内还有 `booksNext` 时，单独用原 `path`、`sha256` 和 `bookOffset:booksNext` 查其余工作簿。`scanTruncated`、`error`、`detailOmitted` 不代表没有标准。遇到 `versionMismatch`，先查修订页及工程师确认的受控版本。核对客户、规格、材料、工位和操作阶段，区分预锁、复紧、检验及不同力矩单位；有冲突并列待确认。
5. 每格写明理由和出处。标准用 `companyStandard`，`reference` 写相对路径、ZIP 内完整成员名、工作表和格号，`note` 写版本、`sha256` 和有值的 `memberSha256`。`sources[].reference` 指到可复查的位置，如 BOM 行、路线工序/行、受控标准条款、工程师决定。扭矩、公差、温度、时间、胶量、测量方法和 HSF/ESD 要求以适用文件为准，可用 `library` 查有出处的术语和条款；资料未给时主 Agent 用 `ask`，子 Agent 在汇报中说明缺什么。不从模型外形或一张图推算参数。HSF/ESD 按工程师答复写时填 `answer`（问题的 questionId），「无」写成「未勾选」。
6. 步骤确实需要看图时，按 `cad-illustration` 让同页图位展示该动作。已有图只有在零件、方向和工序都对得上时才沿用；图尚未核过，不写「见图」冒充已交付。
