# 用公开 STEP 验收本机工作流

该冒烟测试由真实的 `127.0.0.1` TCP 进入 Studio HTTP 服务。从干净的本机库起步，使用内置 A3 横版；不直接写数据库或调用生成器来代替界面用的接口。

## 运行

- STEP 仅使用 [SolidCraft v0.53.0 的公开样件](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)。保存原字节，不重新导出；测试会核对 SHA-256 `ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870`。原件不放进本仓。
- 本机准备 `scripts/sidecars.json` 中固定版本的 [SolidCraft CLI](https://github.com/tangency-labs/solidcraft/releases)：测试会核对版本。测试不下载或安装任何程序，不用模型账号或 API 密钥。
- 给 `SOP_PUBLIC_STEP`、`SOP_SOLIDCRAFT` 设置两个文件的路径，再从仓库根目录运行：

```sh
cargo test --locked -p sop-server --test public_step_http -- --ignored --test-threads=1 --nocapture
```

PowerShell 可用 `$env:SOP_PUBLIC_STEP = '…'` 和 `$env:SOP_SOLIDCRAFT = '…'` 设置路径。临时项目文件夹、合成路线和 BOM、附件、存储以及本机随机端口由测试创建。默认 CI 不下载 CAD，也不执行这条可选测试。

## 看什么

1. 打开文件夹项目，等待真实 STEP 导入。两行合成 BOM 都可匹配同一零件定义的两个实例，不能从名字推断实例分配。
2. 用实际 HTTP 工序接口明确分料、按不同实例路径排两道工序的出图。检查每个已保存配方的工序、焦点实例和视面；下载每张实际 PNG 并计算 SHA-256。
3. 下载生成的 XLSX，按文件摘要签署 R1，核对文件摘要、`输出/` 里的同一份文件。逐页核对工序和 BOM 料号、A3 版式的 O4 图位，沿工作表、绘图和图片关系验证对应的内嵌 PNG 摘要。不能仅凭压缩包里有两张图就通过。
4. 只在第二张工序表改一处合成备注。先用相同的文件名和工作簿类型上传一份拷贝中断的文件，确认 HTTP 返回 400 及读不了文件的说明，R1 和已导出的文件字节、签审历史和门禁、两道工序均不变；此时还没有 R2。
5. 换成完整文件，明确重新提交，确认只新增继承 R1 的 R2。新修订按原字节归档，工序配方不变，两张图仍在各自的工作表，复审不误报正确图片，差异指向被改的工序备注。再次提交完全一致的字节只返回同一 R2，不生成 R3 或重复复审。
6. 在 A02 对同一安装位换一个真实机位重新出图，生成 R3。A01 仍保留原图，A02 的新图必须实际变化且仍落在 O4。把 A02 作业步骤从 R3 的工作表清除并原样回传为 R4：可下载，但明确是不能署名的草稿。重下载 R1 的文件及归档凭证，比较原字节、两图摘要、历史审计和原署名，不能误拿新稿替代。

## 重新生成后的历史下载

第二个独立案例用相同的公开 STEP、合成原件和同一套 HTTP 入口，新建空项目并生成 R1。模拟工程师在签审页按 R1 摘要批准，然后用工序编辑入口只改 A02 的步骤；由真实 SolidCraft 给同一工序的同一图位改出正面图。再生成 R2，按修订号重新下载两份文件。

- 在 R1、R2 中逐页核对 A01、A02 的真实 PNG 摘要、工序与料号、O4 图位和步骤行。A01 沿用原图，只有 R2 的 A02 图和步骤改变；R1 的 XLSX 与批准前下载完全同字节。
- R1 的批准记录、审计和门禁留在 R1，不套给 R2；R2 必须按新改动待确认。再把 R2 的 A02 备注正常改字回传成 R3，核对 R3 保留两页各自的图和新步骤，仍不改变 R1、R2 的文件及批准绑定。

## 已测的小样本

Linux x86_64 使用真实 0.53.0 在 [#176](https://github.com/hxquan-q/sop-studio/pull/176) 合入后复验：导入约 0.51 秒，第一道工序约 1.45 秒、第二道约 0.65 秒，含两次修订和复审校验共约 3.32 秒。两张图的摘要不同，在各自表页的 O4 图位都与本次 HTTP 下载的图一致。不把耗时用于估算复杂整机，也不把某台机器生成的 PNG 固定为跨平台参考值。

在 Linux x86_64 使用当时固定的 0.58.1 复验上述完整流程（含第三次出图、旧文件再次下载和当前草稿拒签）；独立读取三份工作簿，实际内嵌图只在 A02 被替换。

## 验证边界

- 本地 Linux 的真实 SolidCraft、真实 HTTP、OOXML 导出和回传能走通，不能替代真实 Tauri 桌面界面操作、Windows 原生渲染、真实 Rebon ACP／模型服务或 Office 客户端保存。上面的备注编辑由测试使用 OOXML，不声称用 Microsoft Excel 做过。
- [Windows Desktop shell CI 示例](https://github.com/hxquan-q/sop-studio/actions/runs/48261124857/job/148155000221) 通过前端构建、校验并准备固定版本 sidecars、Tauri Rust Clippy；该任务没有打包安装、启动界面或运行上述原生验收。在预备安装的 Windows 机器上执行同一条 Cargo 测试，可补真实 CLI 和 HTTP／OOXML；桌面启动和 Office 打开、保存、回收仍分别验收。已有回收证据和独立脚本见 [Excel 回收验收](excel-return.md)；以真实 Rebon/模型派活是否验过则见 [对话派活](agent-chat.md)。
