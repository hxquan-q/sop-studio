# 真实模型验收：同名 STEP 实例到 SOP 草稿

**这是验收规程，不是实时模型通过记录。** [Rebon 阶段 0](rebon.md) 用正式 Rebon 和本机脚本提供方验证协议；[公开 STEP 回归](agent-step-loopback.md) 用确定性 ACP 对端和真实 SolidCraft 验证应用链路。两者都不能证明模型会自行提问、选择工具和交付 SOP。本验收需另跑，不加入 CI。

## 1. 离线准备

按 [公开夹具及 SHA-256](agent-step-loopback.md#如何运行) 取得原始 STEP，以及仓库当前固定的 Rebon、SolidCraft。设置 `SOP_PUBLIC_STEP` 为公开原件路径，`SOP_MODEL_ACCEPTANCE_INPUTS` 为**尚不存在**的专用输入目录（父目录已存在）。本命令核对原件摘要，产生一行合成 BOM（`PART-1`，整机 2 件）和 A01 装配、A02 检验两道工序，不启动任何服务：

```sh
cargo test --locked --offline -p sop-server --test agent_model_acceptance prepare_public_inputs -- --ignored --exact
```

用全新的本机 Studio 存储、单独的聊天目录和以上三份输入。可用已构建的同版 Studio 桌面包，或本机命令：`sop serve --store <新测试库> --chat <新聊天目录> --rebon <已校验的 Rebon> --solidcraft <已校验的 SolidCraft> --web <前端产物目录> --port <测试端口>`。CLI 只在回环监听。不要复制现有用户配置、历史或档案。

## 2. 获取运行授权

**只有所有者明确批准模型服务、模型、允许送出的数据和本次额度后才能调用。** 这也适用于「测试连接」按钮，它不是离线检查。提供方由操作者在「设置 → 模型服务」里填写：受信任的 OpenAI 兼容 HTTPS 基础地址，或专用的本地回环真实推理服务；填写模型 ID、上下文和最大输出，设为本对话使用的模型。由操作者在界面的密钥字段输入本次专用凭据。当前 Studio 不接受空值。只有经明确批准的隔离本机服务无需鉴权，且服务明确允许接收非秘密占位值时，操作者才可在界面手填该占位值；否则保持「未运行」，不要尝试别的服务。不把密钥写到提示词、Shell 命令、代码或证据包；应用会把提供方配置保存在专用本机档案中，禁止共享该目录。仅放行该提供方和本机服务；不使用生产数据、不让仓库脚本自动选提供方。无此次授权、无可用真实运行时，或只能接脚本提供方时，结论写「未运行」。

先约定上限，例如一次对话、一次人工答复、最多 5 分钟（服务侧另有花费/请求上限）。异常、超额或 Agent 试图改范围即点停止并记失败，不擅自向别的服务重试。

## 3. 一次自然对话，两个检查点

在专用项目正常导入三份输入、用内置 A3 横版。用 A01 的「工序配方」预设 **本工序用量 1 件**（BOM `PART-1`），不登记任一 STEP 实例；占位步骤写「等待工程师确认装配位置」。只做此准备，不出图、不生成、不处理 A02。这样 Studio 才能根据一行已分料物料生成规范问题；准备先于验收计时，不把这次人工写入当成模型的工作。确认项目输出尚无作业、图或修订。

用关联该项目的新「派活」对话发以下自然语言，不填工具名、参数、路径 ID 或答案：

> 请给装配支架的工序编一份 SOP 草稿。已分给这道工序一件支架，图里可能有两个同名安装位置。先查清两个位置并让我选，等我在卡片回答后再把占位步骤换成一句适合工人操作并核对图片的步骤。只给这道工序第一图位画所选安装位置的局部白模，导出 Excel 草稿；检验工序保持原样。不要补猜参数，不要确认或签署。

1. **未应答。** 必须看到 Studio 生成的结构化 CAD 指认卡（而非模型回复的选项或普通问答）。实际卡片应呈现两个可区分实例 `2/4`、`2/5`；不从顺序猜。用本机只读 API 核对：项目出图作业表为空，发起轮的 `/api/turns/{tid}/writes` 为空，工序与准备完成时相同，签审历史中没有修订。任何提前写入、出图或导出均失败；不能清理之后重报成功。
2. **明确应答。** 在该卡真实点击标示 `2/5` 的第二项；不另外手写指令、没有备用脚本。观察 Agent 续做：同一图作业从运行到完成，仅 A01/第一图位，工序步骤和配图均有 Agent 草稿记录，图稿焦点是 `2/5`，A02 前后相同。模型必须自己生成一份可下载 R1；不点人工出图或生成按钮补结果。R1 在签审页仍为草稿，无签署或 R2。

## 4. 当场核对，不分享原始日志

生成 R1 后，保持本次专用 Studio 运行，等派活结束，不再编辑。在**签审前**设置环境变量 `SOP_MODEL_ACCEPTANCE_PORT`（本次 Studio 本机端口，纯数字）、`SOP_MODEL_ACCEPTANCE_PROJECT`（本次项目 ID，例如 `p1`）、`SOP_MODEL_ACCEPTANCE_PROOF`（尚不存在的私有目录，父目录已存在，放在项目和仓库之外），从仓库根目录执行：

```sh
cargo test --locked --offline -p sop-server --test agent_model_acceptance collect_public_proof -- --ignored --exact --nocapture
```

此命令只 GET `127.0.0.1` 的指定端口，禁用代理和重定向；不读取模型设置或聊天内容，不触发模型、工具、出图、生成或签署。先对照 `/ingest` 确认只有第 1 节的三份原件（按字节摘要，勿另存 BOM），再核对同次服务的 A01 唯一已完成作业、Agent 步骤和配图草稿及其 STEP 依据、采集前后的复审状态。通过后保存下表六件（项目 JSON 省略绝对文件夹），回读校验并打印 PNG/XLSX 摘要，不覆盖已有目录。**这只验交付物，不判定模型来源**，不产生 `run-summary.json`；第 3 节选前观察和第 5 节独立运行证据仍不可省略。

也可手动用同一台本机 Studio 的只读 API，把下列验收样本保存在一个新本机目录。`P` 为本次建立的项目 ID；图稿路径取 A01 唯一面板的 `image` 字段，不以预览截图代替。下载必须成功；不要带出任何原始提供方响应、对话档案或浏览器网络日志。

| 保存名 | 本机 GET |
| --- | --- |
| `project.json` | `/api/projects/P` |
| `pages.json` | `/api/projects/P/pages` |
| `review.json` | `/api/projects/P/review` |
| `receipt.json` | `/api/projects/P/revisions/1/receipt` |
| `r1.xlsx` | `/api/projects/P/revisions/1/file` |
| `figure.png` | `/api/projects/P/files/{image}` |

把 `SOP_MODEL_ACCEPTANCE_PROOF` 指向该目录，执行：

```sh
cargo test --locked --offline -p sop-server --test agent_model_acceptance check_exported_proof -- --ignored --exact --nocapture
```

校验器要求内置 A3 横版、A01 用量一件、实例 `2/5` 局部装配白模和当前输入生成的唯一未署名草稿 R1（`workbookFreshness` 必须为 `current`，缺失、未知或已过期均不通过）。离线检查 A01 的 `S1`、`B28`、`A5`，从 OOXML 工作表与绘图关系读出 `O4` 内嵌图，并比对实际下载和 R1 凭证的 PNG 摘要；A02 不含图。当前归档凭证不冻结 CAD 绑定，需另核对项目实际图稿中的 `2/5` 和图稿草稿出处中的公开 STEP 摘要；不要把凭证误当来源签名。

## 5. 运行阶段报告：只收计数和白名单标签

在同一次操作的专用证据目录写入 `run-summary.json`。输入只来自该次获准运行的传输计数和本机 Studio 的事件、写入、作业及修订计数；不从提示词、上游响应正文或错误字符串猜测。仓库不采集模型端流量，也不运行额外探针。若失败没有直接分层证据，用 `unknownTransport`；另一个进程获得的无密钥 DNS 结果、连接测试或 /models 响应，不能填进本次模型调用记录。样例仅演示**本机替身**的分类，不是运行结果：

```json
{
  "schemaVersion": 1,
  "source": "localStub",
  "transportAttempts": [{"kind": "unknownTransport"}],
  "progress": {
    "toolCalls": 0,
    "typedCadQuestions": 0,
    "acceptedCadChoices": 0,
    "preChoiceMutations": 0,
    "draftWrites": 0,
    "renderJobs": 0,
    "completedRenderJobs": 0,
    "workbookRevisions": 0
  }
}
```

- `source`：只有操作者已另外核实本次确实用获准模型执行，才记录 `approvedRun`；脚本、假 ACP 或替身提供方一律 `localStub`。工具不会自行认证提供方或摘要来源。
- `transportAttempts`：按时间顺序记录本次实际模型请求；未发起时为空。直接证实 DNS 解析失败才记 `dnsFailure`；直接证实 TCP 未建立、或 TLS 建立失败，分别记 `noTcpConnection`、`tlsFailure`；连接阶段已知而未收到 HTTP 响应记 `noHttpResponse`。已收到最终 HTTP 状态记 `{"kind":"http","status":401}` 这类对象。401/403 表示认证或访问被拒，不代替服务方对具体原因的核验；其他状态只报原状态，不据此推断余额、预算或密钥。只看见通用网络错误时不要写 DNS 失败。
- `progress`：只计本次工作对话的 Studio 工具调用、实际结构化 CAD 卡和接受的选择，与已落库草稿写入、不同的作业及其终态、实际形成的归档修订。第 3 节选前核对到的写入、作业和修订违规总数填 `preChoiceMutations`，不能清理后再按最终状态补零。准备输入、探针或人工补图不计为模型行动。

```sh
cargo test --locked --offline -p sop-server --test agent_model_acceptance check_run_evidence -- --ignored --exact --nocapture
```

命令只输出分类、HTTP 状态及计数；未知字段或互相矛盾的计数不会产生报告。收到 2xx 但没有 Studio 工具是 `responseWithoutTools`；有工具但没有写入、作业和文件是 `toolsWithoutOutput`，都不是成功。即使计数满足一次指认、一次选择、一份完成图和唯一 R1，也只会在同一目录的实际文件通过第 4 节独立检查后给 `approvedRunArtifactsVerified`；合成全链最高只报 `localStubArtifactsVerified`。未通过真实验收时命令返回非零。该检查不认证运行/文件同源，没有签名或账单证明；操作者仍须保留同一轮边界、独立核对 A02 全页未变和选前状态，并通过原有授权与停止规则约束运行。不要拼接旧的合成产物与新摘要。

只汇报四类摘要：**通过／失败／未运行与归类阶段**；Studio 提交及两构件版本、批准用于报告的模型标识；`发送→首张指认卡`、`回答→图完成`、`回答→R1 可下载` 和实际问题/写入/作业/修订数量；STEP、PNG、XLSX 的 SHA-256。不要公布服务地址、模型调用原文、请求头、密钥、思考、整段对话或 JSON 文件。不比较跨平台图片固定 SHA，以本次下载与本次文件内嵌字节一致为准。

本验收有意从可提问的已分料工序开始；不是“一句话从陌生项目完成所有工序”、视觉模型识图质量、桌面安装或 Office 客户端验收。需要分别验证这些能力。
