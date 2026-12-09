# 工序工作簿的顺序和续页

生成器按项目中已经登记的装订顺序写出现有工序页，不按 SQLite 页面的插入顺序或页签文字推断。没有装订登记的历史工序页仍保持相对次序。不从参考索引、生产或维修流程自动生成工作页，也不把这些参考页的图片插入工序。参考原件可单独审阅。

续页必须有已核对的明确来源、同项目同工序的实际主页，且主页不能是续页。两页均登记装订顺序时，主页必须在前；明确为只放图的续页不允许重新带入工艺正文、工具或物料。读不到或不一致的关联会拒绝生成，不改历史 XLSX；这不是工艺放行或署名动作。

合成 API 端到端验收：

```sh
cargo test --locked -p sop-server --test synthetic generated_workbook_follows_declared_pages_with_correct_bom_and_images
cargo test --locked -p sop-server --test synthetic generation_rejects_cross_operation_or_unverified_continuation_without_new_revision
```

从实际下载的 XLSX 重开生产工序、续页、维修工序三页，核对顺序、所对应物料行、三张独立的 PNG 关系和只读复审。关联异常时没有新修订，旧修订字节不变。该验收不复刻参考工作簿的目录或工艺流程，也不为同一本生成文件添加新的多版式能力。

## Excel 回收后的书册差异

工程师在 Excel 中添加目录后回收，原始工作簿字节及其目录、工序页、图片关系都按原样归档。新增目录是文件级改动，不自动转成项目工序；再次回收仅拖动工作表时，独立审计对照前后共同工作表的相对顺序，标出第一处装订位置变化，留待人工确认。仅添加、删除工作表导致的下标平移不会被重复标为调序。

`cargo test --locked -p sop-server --test synthetic returning_an_engineer_index_keeps_exact_bytes_and_reviews_order_only_changes` 用两份实际回收的全合成 XLSX 验证存档、核对、BOM 与绘图关系；没有自动生成参考目录和工艺流。
