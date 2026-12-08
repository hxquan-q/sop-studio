# Excel 回收验收

结论：生成的工作簿经办公软件打开、改存后收回，门禁能区分“只是重新保存”“真实改了版面”“合法改文字”和“删掉工艺参数”四种情形。本机没有 Microsoft Excel，实测用的是 WPS 表格和 LibreOffice Calc；在 Microsoft Excel 上的同样四步还没跑，正式放行前需在装有 Excel 的机器上用同一脚本补测。

## 怎么测

`scripts/office-return-check.ps1` 每种情形各建一个临时存储：导入夹具，从配方生成一个修订，用办公软件打开、改存，再用 `sop upload` 收回。收回的文件总是和**上一修订**（刚生成的那份）比。

```powershell
cargo build -p sop-cli
.\scripts\office-return-check.ps1 -Fixtures <夹具目录> -Work <临时目录> -Soffice <soffice.com 路径>
```

WPS 通过 COM（`KET.Application`）无界面打开并另存为 xlsx；LibreOffice 用 `soffice.com --headless --convert-to xlsx`，并指定独立的用户配置目录。

## 结果

| 情形 | 门禁 | 复审 | 说明 |
|---|---|---|---|
| WPS 仅保存 | Ready | Pass | 包内部重排、列宽写法不同都不报改动 |
| LibreOffice 仅保存 | NeedsConfirmation | Pass | 两条待确认：列宽由 A–AD 6.4 改为 5.82；13 个形状位置或大小有变化 |
| WPS 在注意事项后追加一句 | NeedsConfirmation | NeedsReview | 新文字原样保留，复审给出旧值和新值，确认后才能署名 |
| WPS 清空工艺参数单元格 | Blocked | Blocked | 两个参数各报一条“工艺参数被删除” |

收回的文件字节都与生成件不同，各自成为新修订；生成件上的署名绑定在它自己的摘要上，不会转到新修订。

## 测试中修正的误报

WPS 另存时把逐列写的 30 个 `<col>` 合并成一条 `min=1 max=30`，宽度不变，旧的比较把它报成“列宽有改动”。现在读取列宽时丢掉没有宽度的项、按起始列排序、把相邻同宽的列合成一段，两种写法读出来一致。

LibreOffice 确实改了列宽并重新锚定了所有形状，这是真实改动，待确认是正确结论。原来每个形状单列一行，会淹没别的改动；现在按工作表合并，超过 3 个时写成“N 个形状位置或大小有变化，如 …”。

## 当前项目没有可核对的工序页

回收入口在新修订归档前，按既有复审使用的工序工作表名称检查范围。如果工程还没有工序页，返回 `excelReturnNoProjectPages`，应先导入资料或建立工序页；如果 Excel 没有任何已知工序工作表，返回 `excelReturnNoMatchingSheets`，应从当前项目下载完整工作簿再编辑，并保留工作表名称。两个错误都不生成新修订，不修改现有图片或署名记录。

这一步不等于审核通过。命中工序工作表后，仍用原来的复审检查缺页、参数、改动和签审；不根据相似名称或顺序自动匹配。合成案例验证了已签版本保持、显式纠正后逐字节原样归档；公开小 STEP 与真实 SolidCraft 验证了包含实际配图的 Excel 经同样纠正后可以收回，且仍保留草稿门禁。
