# 参考 SOP 工作簿结构

参考文件用于选版式，不是已批准的工序路线、分料或加工要求。用于旧文件发现的 `sop` 仍只表示同一页同时有图片和合并区。目录、生产流程图、维修流程图、续页和工序页的外观可能相同；版式指认的 `matches` 也只说明布局有可能适配，不说明页的工艺用途。

受控模板可在 OOXML 工作簿的 `definedNames` 中登记工作表局部的常量 `SOP_SheetRole`，`localSheetId` 是该表在工作簿中的零起始位置。唯一接受的引号内常量是 `cover`、`contents`、`productionFlow`、`repairFlow`、`operation` 和 `continuation`。例如：

```xml
<definedName name="SOP_SheetRole" localSheetId="2">"productionFlow"</definedName>
```

这不是 Excel 内置角色名，也不执行名称里的公式。旧书没有声明时是 `notDeclared`；同一工作表重复登记、用公式代替常量或使用不支持的值时是 `invalidDeclaration`。页签、生产或维修标题、图片和文件名都不会补猜工序。即使有可信的页面用途声明，也不绑定项目工序、继承签审、自动造页或搬用参考工艺。

[Microsoft 的 OOXML 命名及工作表范围说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/16c3c118-f358-493d-a99f-4c85ca834c00)。

## 选版式与只读参考

带角色声明的混合工作簿，只自动选用明确声明、可读且可见的工序页。目录、生产流程、维修流程、续页和未声明页仍保留，不能作为工序母版或影响母版的字段格样式。完全没有角色声明的旧文件继续用原有视觉识别。识别到一份参考原件，不代表其中所有表都能用作工序。

版式草稿中，`GET /api/library/drafts/{id}/reference` 下载经过摘要核对的原件；`GET /api/library/drafts/{id}/reference-sheet?sheet=…` 只预览该页，不改变草稿、工序或审阅状态。下载保留目录和各页原有顺序、打印区域和绘图关系，两类流程图不共用图片位。参考页不会自动复制进新 SOP 或绑定为工序续页。

接口验收：`cargo test --locked -p sop-server --test synthetic mixed_reference_preserves_flows_but_only_work_page_can_seed_layout`。同一份合成文件的生产、维修流程拥有各自的版式和可区别的有效 PNG；从下载的 XLSX 沿工作表与绘图关系重新找到图片，并核对原件字节一致。

## 本机首次用途登记

旧版无声明工作簿可以先用只读单页预览核对，再用 `GET /api/library/drafts/{id}/reference-roles` 查看原件声明和本机登记。身份包含原件摘要、从零开始的工作表下标及精确页名。选择用途后，向同一路径 `POST {"identity":{…},"sheetKind":"contents","by":"工程师名称"}` 登记；给出登记人、工作表用途与准确身份即可，不需要填写或复制工艺参数。

用途登记和原件分开保存，不改选中的母版、原始工作簿、工程工序或签审状态。重新打开本地服务后仍可查证，另建草稿或改动原件不会自动继承旧登记。旧身份、错误下标和重复登记会被拒绝。

## 更正、撤销和参考续页

`PATCH /api/library/drafts/{id}/reference-roles` 需原身份、最近的 `expectedDecisionId`、登记人及 `change`（`{"kind":"set","sheetKind":"repairFlow"}` 或 `{"kind":"revoke"}`），双方原件证据与历次决定分开保存。用 `GET /api/library/drafts/{id}/reference-roles/history?sheetIndex=…` 核对旧用途、更正和撤销。旧决定号不能覆盖新决定。

明确登记的生产/维修流程只作参考；只有工序可以选作母版。同一草稿一旦有人工记录，尚未明确归类的旧表不能再凭外观入选。撤销不会改原件的声明，也不会在原件未声明时自动判为工序。未登记过的历史草稿维持旧流程。原件明确说不是工序的情况下，本地反向标签不覆盖该声明。

续页只能从该草稿的同一份原件里明确指定一张已人工登记且可见的工序主页（`change.parentSheet` 为该页的完整身份）；仍有续页引用时不能撤销或改掉主页的工序用途。这个关系仅供参考，不会创建项目工序页、确认分料、抄用流程或写入任何工艺参数。
