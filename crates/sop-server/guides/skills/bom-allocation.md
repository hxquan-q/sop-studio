# 技能：BOM 匹配与工序分料（bom-allocation）

目标：每道工序的物料表与工艺路线、受控 BOM 数量严格一致，不漏料、不超配、不臆测分摊量。

## 执行步骤

1. **导入待核项（bomMatch）**：
   - 调用 `import_findings` 查所有 `bom:` 开头待核项，配合 `bom` 与 `occurrences` 整理候选实例。
   - 把同类待核项合并进一次结构化 `ask` 交工程师裁定，并把对应待核项编号全部填进 `findings`。
2. **工序类别与分料草稿（draft_operation）**：
   - 起草每道工序前，先调用 `draft_operation` 写入：
     - `kind`：`prefabrication` / `assembly` / `testing` / `inspection` / `packing` / `repair`；
     - `materials`：按本工序实际投料填 BOM 行号、数量（`count` / `measured` / `asNeeded`）与出处；
     - 无新增投料的检验/调试/紧固复检工序设 `noNewMaterial: true`。
3. **硬约束**：
   - 严禁把分料只写在步骤正文里而不填进物料表。
   - 当某物料跨多道工序共用且单工序分摊量不明时，不要用整机用量代替，应通过 `ask` 请工程师明确分摊量。
   - 整机用量为数值的物料，本工序也必须写数值，不能写「按需」。
