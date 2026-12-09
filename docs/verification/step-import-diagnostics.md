# STEP 导入诊断

文件夹导入中，只有实际读入 STEP 装配的失败才附带 `diagnostic.stage = readStepAssembly`。浏览器的导入作业和文件夹状态、MCP `files` 都看到相同原因、代码和下一步。取消、BOM、资料选择和其他阶段继续原有处理。

- `engineUnavailable`：读入引擎未能正常启动或提供可用版本。检查本机配置，再重试。
- `engineExited`：进程未成功结束，实例树未发布；若系统提供数字退出码可一并核对。退出本身不证明内存不足或 STEP 格式错误。
- `requestRejected`：引擎成功结束，但结果信封报告实例树请求未完成。可先用受控 CAD 核对原件或重新导出。
- `missingResult` / `invalidResult`：没有实例树数据，或收到的数据不能展开可用实例树。
- `invalidCache` / `localIo`：本机缓存内容、原件或结果无法读取。原因尚不能归到 STEP 格式或几何本身。

诊断不包含原始 stderr、引擎路径、项目路径或结果里的原始错误全文。不因诊断增加超时、重试次数或跳过原件检查。工程师可以用项目资料中的显式重试继续使用已在项目文件夹的原件。

`cargo test --locked -p sop-server --test step_import` 经过实际 API 和本机 MCP，用合成子进程验证正常退出码、空结果及结构化拒绝；这些用例只验证进程协议和公开信息，不模拟真实 CAD 成果。

## 用原件显式重试

工程师的显式重试可以重新计算当前引擎版本与原件 SHA 对应的无效实例缓存。原件仍在项目文件夹中，无需重复上传。有效缓存照常复用；只有引擎重新读出可展开的实例树才写进缓存并继续导入。引擎仍失败或作业取消时不把半成品发布为缓存或项目资料。网页自动读取或 MCP 查看状态不会重新计算已报失败的同组输入。

使用固定版本本机 CLI 与[公开双圆柱 fixture](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)复验：

```sh
cargo test --locked -p sop-server --test step_import explicit_retry_rebuilds_invalid_cache_from_existing_public_step -- --ignored --exact
```

用 `SOLIDCRAFT_EXE` 和 `SOP_TEST_CYLINDER_TWICE` 指定本机路径。先以无效缓存触发失败，再让首次人工重试模拟引擎非零退出且不交付结果，最后由真实 CLI 从同一份公开 STEP 成功重建一层装配和两个带几何的子件实例。核对失败时无工序页、无新原件归档，恢复后只有一组已归档的原件且摘要不变。

## 装配读取尚未返回

如实读取 `GET /api/imports/{id}`、作业列表、资料目录或 MCP `files` 时，正在运行的作业保留原有 `stage`，并可提供 `progress`：应用阶段 `phase`、本次作业登记后的整秒 `elapsedSeconds`、当前阶段经过的整秒 `phaseElapsedSeconds`。这是本次应用运行中的采样值，不是 SolidCraft 心跳、百分比、预计完成时间或超时判断。没有改变作业取消、重试和签审行为。

复用合成读取器在 app 已进入 STEP 读取后等外部测试标记，轮询多个入口应看到同一个作业和增长的耗时，此时仍没有导入记录。解除测试等待后，读取器正常退出但未交回实例树，才显示 `missingResult` 并移除进行中信息。对照的固定版本 SolidCraft 与公开双圆柱 STEP 仍应在显式重试后读取并归档一次。

## 使用的生产 BOM 来源

不带参考作业指导书的文件夹导入，也可在本机 `GET /api/projects/{id}/ingest` 查 `bomSource`：实际归档 BOM 的项目文件夹相对路径、SHA-256 和可定位的明确工作簿声明。报表不会从文件名、BOM 料号或项目修订推断来源版本；若没有明确值，声明项留空。既有归档不会重新扫描，也不把 BOM 声明写成 Excel 修订或自动放行。

用公开双圆柱 STEP 和合成含修订的 BOM，先失败再显式重试，检查失败时不生成导入报告，成功后证明报告、归档哈希与原件一致。工作文件夹换成新 BOM 时，文件夹现状标出变化，历史来源证据不跟着改变。
