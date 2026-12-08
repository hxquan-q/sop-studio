# STEP 导入诊断

文件夹导入中，只有实际读入 STEP 装配的失败才附带 `diagnostic.stage = readStepAssembly`。浏览器的导入作业和文件夹状态、MCP `files` 都看到相同原因、代码和下一步。取消、BOM、资料选择和其他阶段继续原有处理。

- `engineUnavailable`：读入引擎未能正常启动或提供可用版本。检查本机配置，再重试。
- `engineExited`：进程未成功结束，实例树未发布；若系统提供数字退出码可一并核对。退出本身不证明内存不足或 STEP 格式错误。
- `requestRejected`：引擎成功结束，但结果信封报告实例树请求未完成。可先用受控 CAD 核对原件或重新导出。
- `missingResult` / `invalidResult`：没有实例树数据，或收到的数据不能展开可用实例树。
- `invalidCache` / `localIo`：本机缓存内容、原件或结果无法读取。原因尚不能归到 STEP 格式或几何本身。

诊断不包含原始 stderr、引擎路径、项目路径或结果里的原始错误全文。不因诊断增加超时、重试次数或跳过原件检查。工程师可以用项目资料中的显式重试继续使用已在项目文件夹的原件。

`cargo test --locked -p sop-server --test step_import` 经过实际 API 和本机 MCP，用合成子进程验证正常退出码、空结果及结构化拒绝；这些用例只验证进程协议和公开信息，不模拟真实 CAD 成果。
