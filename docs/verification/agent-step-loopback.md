# Agent 对话从公开 STEP 到可下载 SOP

这是本机真实 HTTP 的选择性端到端测试，不是模型质量评测。测试替身通过 ACP 帧接入正式运行时，走真实工具许可与 TCP 上的 MCP；导入、CAD 解析和出图、归档与工作簿生成使用正式代码，不替换 SolidCraft。

## 如何运行

1. 取 [公开双圆柱 STEP 原件](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step) 的原始字节，SHA-256 为 `ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870`。将 `SOP_PUBLIC_STEP` 指向该文件。
2. 让 `SOP_SOLIDCRAFT` 指向受支持的本机可执行文件。版本与 `scripts/sidecars.json` 固定的 CLI 一致；当前为 [SolidCraft 0.63.0](https://github.com/tangency-labs/solidcraft/releases/tag/v0.63.0)。用发行页的校验文件检查下载件。
3. 从仓库根目录运行：

```sh
cargo test --locked -p sop-server --test agent_public_http -- --ignored --test-threads=1 --nocapture
```

测试只监听随机的本机回环端口，临时目录里生成合成 BOM 和路线。不自动下载，不使用真实模型账户或生产资料。

## 验什么

- 经对话附件上传三份原件，Agent 用实际 MCP 工具建项目并导入；读取归档 STEP 摘要，确认同一零件定义的两个候选没有被自动分配。
- 对端通过 `ask.cadSelection` 请求选件，由 Studio 用归档 BOM、STEP 摘要与当前工序生成两个规范候选。普通问题即使带模型填写的 CAD 来源，答复也不会产生选件状态；给结构化提问自行塞入选项、答错对话或选不存在的索引也不能确认。两个实例都真实存在。正式回答前请求出第一个实例、试拍第二个实例后请求正式挂图、确认第二个后再尝试第一个，均收到可执行的指认提示，且没有作业、页面写入、图或修订。Agent 从真实 MCP 读回第二个实例后，才按该回执写步骤和建立唯一一个出图作业。
- 原生作业经同一编号从运行到完成。A01 的草稿配图引用实际实例和原件摘要，A02 不变。Agent 自己调用生成，公开事件给出下载修订及摘要；未人工确认的文件仍是草稿。
- 读取 XLSX 的正确工序、BOM 料号、步骤、O4 图位。独立沿工作表与绘图的 OOXML 关系读出 PNG，比对原生下载的字节及归档凭证；A02 不含该图。凭证只说明归档中观察到的内容，不冒充冻结了来源绑定。

## 几何与试拍复验

使用前述两个环境变量，针对同一公开 STEP 验证 Studio 工具返回的世界几何和最终工作簿：

```sh
SOLIDCRAFT_EXE="$SOP_SOLIDCRAFT" SOP_TEST_CYLINDER_TWICE="$SOP_PUBLIC_STEP" \
  cargo test --locked -p sop-server --test native_source_recovery \
  native_agent_explores_world_geometry_then_reuses_its_preview_in_a_workbook -- --ignored --exact
```

- `cad_tree` 按父级分页区分 `2/4` 和 `2/5`。`cad_properties` 的质心 X 分别是 0 和 75 mm。用 `cad_pick` 命中的场景实体全名查询 `cad_topology`，圆柱轴分别沿 Z、X；`cad_measure` 的圆柱面最近距离为 50 mm，不是两轴线的距离。
- `cad_preview` 不产生页面写入或修订。将 `reuse` 加图位交给 `render` 后，读回相机应一致，生成的 XLSX 应嵌入对应图位的 PNG。模拟归档 STEP 被替换后，已加载的会话也不得继续返回原有查询结果。
- 对话测试还在工程师选件前查询位置和试拍，确认非视觉会话只收到几何信息，试拍不会代替指认、绕过正式出图门禁。

- `cad_placements` 对双圆柱的同一 `definitionId` 返回两个不同位姿，第二个实例的世界变换平移 X 为 60 mm（不是质心 X）。
- 同一测试文件的 `native_unmatched_proposal_requires_a_current_engineer_choice_even_for_one_path` 用没有图号的合成 BOM，按未匹配定义找到两个实例。主席位提议一个实例后，原匹配不变，未指认前不能挂图；同路径重提也会使旧问题和旧答复失效。工程师指认后，测试读回正式图位与 XLSX 嵌图，核对复审摘要及草稿状态。这是脚本化 MCP 验收，不测试真实模型的推理。

## 等候工程师期间重开

第二条测试在提问轮结束、工程师未答复时，关闭实际 HTTP 监听，等服务独占的 Tokio 运行时销毁、服务线程退出并确认旧 ACP 读写端均已释放后，再打开同一份项目库。事件流用 `Last-Event-ID` 取回原问题，尚无工序图或 XLSX；按真实对话接口选第二个实例后，运行时重新连接并接回测试 ACP 会话。模拟重复提交同一答复，服务器返回冲突，不再开一轮。

继续只出一次图并生成 R1。从旧游标重复连接两次，必须看到相同事件、仅一条答复及各一份出图和工作簿回执。再关闭并重开服务，从持久存储核对原轮次、步骤、配图草稿、R1 文件的原字节与凭证仍一致，R2 不存在。这里销毁并重建本机服务运行时，不是操作系统重启；也未测试出图进行中强制杀进程或真实 Rebon 的进程退出。

真实 Rebon 模型推理、Windows 桌面和 Office 客户端不在这一验收范围。另见[需单独授权的真实模型验收](live-model-sop.md)。
