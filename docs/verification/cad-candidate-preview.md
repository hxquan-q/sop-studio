# CAD 候选位置核对

工序选件问题中的候选来自同一项目、工序页、工序物料、BOM 记录和受控 STEP。应用通过 `GET /api/conversations/{cid}/questions/{qid}/cad-preview` 读取最新轮次中尚可答复的 Studio 选件问题；非选件问题、其他对话、已回答、后续轮次或已改变的依据不能复用该结果。已正常结束的当前轮次仍可核对未回答的问题。

接口只读。工程师先用现有查看器打开三维模型，之后预览使用同一 SolidCraft 会话和已导出的 GLB；查看器忙、没打开或已换源时不自动开作业。用返回的 `projectId`、`step` 和 `model` 对照当前加载的查看器内容，没有对应模型不要叠画。预览不回答问题，不保存配方、图位或修订，不代替工程师确认。

## 公开夹具复验

使用 [SolidCraft 0.58.1 官方发行件](https://github.com/tangency-labs/solidcraft/releases/tag/v0.58.1)和同一[公开双圆柱 STEP](https://github.com/tangency-labs/solidcraft/blob/v0.53.0/tests/step-conformance/cylinder_twice.step)，填入本机路径：

```bash
SOLIDCRAFT_EXE=/path/to/solidcraft-cli SOP_TEST_CYLINDER_TWICE=/path/to/cylinder_twice.step \
  cargo test --locked -p sop-server --test native_source_recovery \
  preview_current_cad_question_from_existing_viewer_without_writes -- --ignored --exact
```

用相同装配定义的两个实例核对位置：`2/4` 的世界毫米包围盒是约 `[-10,-10,0]–[10,10,30]`，`2/5` 是约 `[60,-10,0]–[90,10,20]`。从两个位置向下拾取应该分别命中 `2/4` 和 `2/5`。包围盒可定位实例，不表示其精确裁剪轮廓、可见性或工艺安装位置。每次明确打开预览时再读取，不用轮询；为核对来源，服务会在读取引擎结果前后校验 STEP 字节，大文件可能耗时。
