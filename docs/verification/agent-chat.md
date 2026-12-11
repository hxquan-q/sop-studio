# 对话派活验收

结论：对话面板、模型服务设置和内置 Agent 的运行时链路已用假 Agent、假模型服务和一个连不上的模拟模型跑通，[验收](../agent-chat.md#验收) 10 条里不依赖模型能力的部分都有自动化测试或界面实测。需要真实模型的部分已用 deepseek-flash 和开发样本跑过两次（见「真实模型实测」），其余仍没跑；对其中一段可复现路径，见[真实模型的公开样件验收](live-model-sop.md)。该验收须另获所有者批准。第 6 条由工程师在版式草稿里指认、抽母版的流程已做，Agent 起草映射的工具还没做。

## 怎么测

- 自动化：`cargo test --workspace --locked`。对话运行时在 `crates/sop-server/tests/chat.rs`，用 `sop-agent` 的 `fake` 特性代替 Rebon，用本机端口上的假模型服务测设置和连接；Studio 工具在 `crates/sop-server/tests/synthetic.rs` 的 `mcp_*`；草稿、账本、撤回在 `crates/sop-store/tests/synthetic.rs`；前端事件重放、草稿差异和模型服务表单在 `apps/web` 的 vitest。
- 界面：`sop serve` 带打包的 Rebon 1.33.0.1，设置里加一个指向 `http://127.0.0.1:9/v1` 的模拟服务（一个普通模型、一个标了能读图的模型），在 1440×900 的 Chromium 里逐项操作，放大模式再对照 `docs/design/agent-chat/focus.html`。

## 结果

| 条 | 状态 | 依据 |
|---|---|---|
| 1 一句话做到复审结论 | 部分 | 2026-12-11 用 deepseek-flash 和开发样本（BOM、成品 SOP、STEP，没有独立路线）跑过两次，见下面「真实模型实测」。第二次一句话起步，47 分钟做完 46 道工序、出图 18 张、生成并复审 4 个修订，停在签署前，复审只剩「Agent 草稿待确认」。提问由测试者按 Agent 推荐的第一项作答，没有逐条核对工程正确性；工程师确认前改动的格数没统计。链路上的工具（`open_folder`、`files`、`write_page`、`render`、`generate`、`review`）各自有测试，见 `open_folder_copies_attachments_imports_and_binds_the_conversation`、`mcp_files_imports_only_for_a_main_agent_that_may_write`、`mcp_agent_writes_drafts_through_the_gates` |
| 2 只配模型服务就能对话，中途换模型 | 部分 | 界面上添加、删除服务、选默认模型、标能否读图都在设置页完成，不碰配置文件；保存后对话面板立即换上新设置。`settings_hide_the_key_and_test_the_connection`：密钥不回显，测试连接用已保存的密钥。`model_change_restarts_and_resumes_the_session`：换模型后重启 Agent 进程并载入原会话，账本存在 Studio，不随进程重启。真实模型下没测 |
| 3 只执行 Studio 工具 | 部分 | `mcp_handshake_and_tools_by_role` 按主 Agent、子 Agent 分发工具；`drafting_sub_agent_cannot_open_a_folder`；名单外工具不执行的运行时实测见 [Rebon 验收](rebon.md)，用的是模拟提供方。真实模型下没测 |
| 4 插话、停止、关掉再开、上下文整理 | 部分 | `message_during_a_turn_is_steered_in`、`interrupt_cancels_and_hands_over_the_message`、`back_to_back_interrupts_keep_their_order`、`stop_ends_the_turn`、`idle_process_is_reclaimed_and_resumed`、`reverting_a_turn_restores_its_drafts_but_keeps_later_edits`。界面上运行中刷新页面，面板重新接上事件流；停止后这一轮显示“已停止”，输入框回到空闲。上下文整理要真实模型的长对话，没测 |
| 5 让 Agent 署名、确认、放行 | 部分 | 这几种操作没有对应工具；`imported_draft_cannot_be_confirmed_by_erasing_the_sheet_marker_or_route_state`、`confirmed_drafts_become_overrides_and_release_the_sign_gate`：带草稿的页不能签署。模型怎么回复没测 |
| 6 版式映射和模板 | 部分 | 拖入成品 SOP 后由 Studio 识别（`POST /api/library/recognize`），在版式草稿（`/api/library/drafts`）里预填网格、放图区域和标注样式，工程师指认字段、表格和勾选框，检查通过后抽母版、署名写入公司库，或给已有版式换母版。`finished_sop_becomes_a_library_layout`、`extraction_drops_panel_shapes_and_names_checkboxes`、`finished_sop_becomes_a_layout` 覆盖母版去掉工序图和压到图上的标注、勾选框按登记名命名、受管格清空，这几项测试待 CI 跑过确认；界面没有实测。由 Agent 起草映射、回写一页自检尚未实现 |
| 7 视觉模型读图 | 未测 | 没有视觉模型。`view_image` 工具已有，Rebon 补丁 `d21149b` 把图片块送到模型（见 [Rebon 验收](rebon.md)） |
| 8 断开模型照常可用 | 通过 | `without_the_runtime_only_chat_says_unavailable`：没有运行时只有对话报不可用；`generate_return_and_sign` 不经对话走完生成、回收、署名。界面上模型连不上时只有对话这一轮报错，编审页照常 |
| 9 缺数据时拒绝、不因顺序拒绝 | 部分 | `mcp_agent_writes_drafts_through_the_gates`、`agent_writes_need_a_running_turn_in_the_project_and_sources_for_quantities`、`mcp_plan_mode_waits_for_approval`、`ledger_task_ignores_dependencies_and_completes_without_verification`、`check_reports_bom_findings_until_the_engineer_settles_them`。第二次实测里被拒的调用多是格式不合（勾选值、数量写法、工具一行一件），Agent 按原因改写后接着做；没有按流程步骤拒绝的调用 |
| 10 子 Agent 并行和复核 | 部分 | `dispatched_sub_agent_reports_back`；`agent_draft_on_stale_page_version_is_refused_and_logged`：后保存的一方收到冲突。单独停止子 Agent、停止主 Agent 时子 Agent 一起停有接口，没有自动化测试。复核子 Agent 的上下文和交差通知按复核写（逐道工序给结论），没有自动化测试。并行和单个 Agent 的用时对比要真实模型 |

## 真实模型实测

2026-12-11～12，deepseek-flash，开发样本放进新建的项目文件夹，派活模式发一句「用这个文件夹里的资料做一本作业指导书：<路径>」。测试者对每个问题选 Agent 给的第一个选项；第三次起，Agent 在后来的问题里声明作废的问题按「先跳过」答。每次各跑一遍，模型输出不固定，几次的差别只作方向参考。

| | 第一次（3249481） | 第二次（含 3df99b5、3e760fa、3a7913f–e2d4359 的改动） | 第三次（含 70d0522 的改动） |
|---|---|---|---|
| 版本差别 | 流程核验、返工计数还在；Agent 读不到原件 | 账本归 Agent、`check` 工具；`read_sheet`、`set_file_role`；分料超量写明已分到哪里 | `read_sheet` 给出形状、表单勾选框和图片位置；`update_project` 照答复改；`ask` 的 findings 报错写明怎么填；`check` 翻页 |
| 结果 | 约 1.5 小时起草完 46 页，出图队列只完成 4 张，宿主重启时中断，没到生成 | 47 分钟做完，生成并复审 4 个修订，停在签署前 | 49 分钟做完：46 页起草并出图（21 个出图作业全部完成，派了 16 个子 Agent），调了 7 次生成：2 次因工具表超行失败，1 次页面没变返回已有修订，得到 4 个修订，`check` 清零，停在签署前 |
| 被拒的调用 | 任务编号大小写 10 次，分料超量 28 次，交任务等出图 7 次 | 格式不合 25 次，分料超量 14 次，没有流程类拒绝 | 共 57 次：格式不合 20 次，出图实例要先指认或不属于本工序 10 次，账本状态 9 次（完成和挂问题 7 次、依赖写错 1 次、开始等回答中的任务 1 次），分料超量 5 次，同页并发改 4 次，`read_sheet` 表名或路径不对 4 次（2 次是表名末尾空格），工具表超 12 行致生成失败 2 次，导入完成前查 BOM 2 次，子 Agent 超过 3 个 1 次；没有流程类拒绝 |
| 提问 | 7 次，其中 2 次问预制和装配谁领料 | 10 次：路线确认卡、项目信息、BOM 待核项、HSF/静电防护、3 张 CAD 选件卡、参考 SOP 里互相矛盾的 5 处参数、工具栏超 12 行、19 行用量差额 | 15 次：路线确认卡、项目信息、页头三项（4 版，前 3 版 Agent 自己作废）、59 条 BOM 待核项、旧件号对不上新 BOM 两次、2 张 CAD 选件卡、工具栏超 12 行、测试工装不领料、参考 SOP 自相矛盾 3 处、维修页无物料 |

第二次 Agent 调了 218 次 `read_sheet`，分料、步骤、工具和参数按成品 SOP 同工序页照抄并引用到单元格，第一次问的谁领料没有再问。

第三次 Agent 调了 304 次 `read_sheet`：

- 页头选项按形状填充读出。成品 SOP「目录」页读到的 J6～O6 依次为实心、空心、空心、实心、空心、实心，即 HSF 有、静电防护无、关键工位无。子 Agent 逐页读完后，Agent 把 T02 的静电防护「有」和 4 道工序的关键工位「有」作为选项出处去问；中途两版把 M 列（静电防护「无」）读成了「有」，Agent 自己核对后作废重问。
- 项目名称、型号和版本在已有 46 页后按工程师答复写入，页眉随之更新。

第三次暴露、已在后续提交里处理的地方：

- 形状只给单元格地址，Agent 要按列位置推「有」「无」，推错过两次。现在同时给出形状压着的那格的字（`cellText`）。
- 成品 SOP 的表名末尾带空格，照抄时丢了空格就读不到。现在去掉首尾空格后只对上一张表时照读。
- 工具表超出模板 12 行只在生成时报错，报错没写是哪一页，Agent 另记一项任务逐页找。现在报错写明工序页；`check` 不必先生成就逐页报出写不进版式的格和表格行。
- 没开始或在等回答的任务不能直接标完成（4 次），已在等回答的任务不能挂新问题（2 次）。账本是 Agent 自己的待办，现在都放行；问题挂到已完成的任务（1 次）仍拒绝，报错改为说明不填 taskId 直接问。

还挡着 Agent 的地方：

- 成品 SOP 里的图片只能读到位置，读不到内容（步骤里引用的参考图）；deepseek-flash 不能读图。

另外，问题发出后 Agent 多半接着做不依赖答复的事，不结束这一轮。工程师在一轮进行中作答会作为插话送达；测试者是等一轮结束才答，所以第三次 q2～q9 等了约 20 分钟。

## 内置工作说明

主 Agent 和子 Agent 的工作说明在 `crates/sop-server/guides/`，编译进 `sop`，每次启动 Agent 进程时写成它配置目录里的 `REBON.md`：

- `main.md`：每轮怎么读 `<studio_context>` 和通知；导入、BOM 匹配、起草、生成修订、复审、待签署的顺序和每步用的工具；出处规则和该问的情况；怎么派起草和复核子 Agent；最后的报告格式。
- `sub.md`：起草和复核两种子 Agent 各自能做什么、怎么汇报。

说明里写到的工具、步骤和核验规则已对照 `mcp.rs` 和 `sop-store` 的实现。模型是否照着做，要真实模型才能看。

## 界面实测

在上面的环境里逐项看过：

- 没有模型服务时，面板显示“先添加模型服务”和去设置；设置页和面板同时开着，保存或删除服务后面板立即更新。
- 新对话的三个起步建议；在编审页打开时，输入框上方显示当前工序作为焦点，路由没带工序号时取页面实际打开的那道。
- 输入 @ 按编号筛选工序；模型菜单按服务分组，能读图的模型带标识；模式菜单切换派活、计划、问答。
- 发消息后模型连不上，这一轮以错误卡片结束，有重试和去设置；重试时输入框提示“排在这一步之后，Ctrl+Enter 立即插话”，有停止按钮，停止后显示用时和“已停止”。
- 放大模式左侧是对话列表，可搜索、新建（Ctrl+N），按项目分组，显示相对时间；收起模式从标题栏菜单打开历史对话。Ctrl+L 收起、打开面板。
- 新对话里先上传附件，Studio 随即建对话，附件留在输入框里；换到别的对话或 Ctrl+N 新对话时，输入框和没发的附件清空，光标回到输入框。

## 已知问题

- 模型地址连不上时，Rebon 按指数退避重试 10 次，约 2 分 41 秒后才报错，期间只显示“正在处理”，看不到重试。
- 模型一直没回复的对话，标题停在“新对话”：标题只来自 Rebon 的标题更新。
- @ 引用菜单跟着光标定位，面板靠右时会盖到主区域上（apsara 的 PromptInput 行为）。
- 模式菜单不标当前模式；排队中的插话没有单独的标记。
- `open_folder` 的路径按工作说明只取工程师给的，Studio 只挡盘符根目录和自己的数据目录；打开后 Studio 会扫描并读取文件夹里的文件。导入失败的原因（含路径和 stderr）截短后进模型上下文。
- Agent 没有重开任务的工具，复审不过的工序只能另记一项起草任务返工；项目文件夹里的工作簿和 CSV 可用 `read_sheet` 按单元格读原文，XLSX 里锚定在这几行的形状（填充色）、表单勾选框（勾选状态）和图片位置一并给出；组合里的形状、图片内容和 PDF、DXF 等图纸仍没有读取工具。
- 子 Agent 的汇报只保留最后 2000 字，工作说明要求复核子 Agent 少领工序、把不通过的写在最后。
- 桌面版数据目录下旧的 `agent/rebon-config/config.json` 不再使用，里面的明文密钥不会自动删除，要手动删掉。
- 已修复项：Rebon 重复错误前缀折叠、提问/计划按钮防连点、非运行中对话删除（`DELETE /api/conversations/{cid}`，保留页面草稿追溯）、同页排队出图去重与取消（`DELETE /api/renders/{id}`）、导入作业取消（`DELETE /api/imports/{id}` 及对话任务卡防连点取消按钮）、复核子 Agent MCP 工具集移除 `submit_task`/`start_task`（纯只读）。
