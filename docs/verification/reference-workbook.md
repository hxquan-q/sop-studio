# 参考 SOP 工作簿结构

参考文件用于选版式，不是已批准的工序路线、分料或加工要求。用于旧文件发现的 `sop` 仍只表示同一页同时有图片和合并区。目录、生产流程图、维修流程图、续页和工序页的外观可能相同；版式指认的 `matches` 也只说明布局有可能适配，不说明页的工艺用途。

受控模板可在 OOXML 工作簿的 `definedNames` 中登记工作表局部的常量 `SOP_SheetRole`，`localSheetId` 是该表在工作簿中的零起始位置。唯一接受的引号内常量是 `cover`、`contents`、`productionFlow`、`repairFlow`、`operation` 和 `continuation`。例如：

```xml
<definedName name="SOP_SheetRole" localSheetId="2">"productionFlow"</definedName>
```

这不是 Excel 内置角色名，也不执行名称里的公式。旧书没有声明时是 `notDeclared`；同一工作表重复登记、用公式代替常量或使用不支持的值时是 `invalidDeclaration`。页签、生产或维修标题、图片和文件名都不会补猜工序。即使有可信的页面用途声明，也不绑定项目工序、继承签审、自动造页或搬用参考工艺。

[Microsoft 的 OOXML 命名及工作表范围说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/16c3c118-f358-493d-a99f-4c85ca834c00)。
