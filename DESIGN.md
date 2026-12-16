# Design

<!-- impeccable:design-schema 1 -->

界面基于 shadcn/ui（radix-nova）和 Tailwind v4。组件在 `apps/web/src/components/ui`，令牌在 `apps/web/src/globals.css`。有现成组件就用组件，不手写同类控件，不写新的 CSS 文件。

## 气质

中性工作台：近白表面、发丝描边、墨色主操作（`primary` 是 `#18181b`）；蓝 `info` 只标运行中的动作，琥珀 `warning` 只留给等工程师处理的事，绿 `success` 只表示完成。纸面（作业指导书预览）是主角，外围的界面退后。布局参考 Linear 与 shadcn 桌面应用：侧栏与主区分栏贴合，不用浮动窗口和大圆角。

## 布局

主工作台由左侧 Agent 对话和右侧工作簿画布组成，桌面可拖动分隔线（默认对话 44%），窄屏一次显示一侧。项目切换和项目设置从顶栏进入。桌面下侧栏（`w-[236px]`、`bg-sidebar`、右侧发丝线）常驻；主区白底直接贴合，不再套浮动窗口。

画布顶部显示工作簿，底部标签定位到工序的具体工作表或续页。名称框显示所选位置，编辑栏显示单元格内容。表格独立横向和纵向滚动。

## 令牌

| 用途 | 类名 |
|---|---|
| 正文 / 次要文字 | `text-foreground` / `text-muted-foreground` |
| 分隔与描边 | `border`（默认色已是 `border-border`） |
| 选中、当前项 | `bg-primary-soft text-primary` |
| 完成 | `bg-success-soft text-success` |
| 等工程师（待确认、待回答、草稿） | `bg-warning-soft text-warning` |
| 冲突 | `bg-conflict-soft text-conflict` |
| 复审、Agent 写入 | `bg-review-soft text-review` |
| 错误、阻断 | `bg-destructive-soft text-destructive` |

工作台中的状态统一用 `WorkbenchStatus`（封装 `Badge variant="outline"`），不在业务页拼颜色。未知、未运行、没有数据都不是「成功」；不要用绿色代替后端结论。Agent 执行过程里正常返回的工具调用用 `neutral`，绿色留给任务、出图和产物的完成；彩色只给需要处理或仍在进行的项。

## 字与密度

- 界面字体随包附带 Inter Variable 与 JetBrains Mono Variable（`@fontsource-variable/*`），中文回退到 Noto Sans SC / PingFang SC / Microsoft YaHei UI。正文默认 13px，内容段落用 `text-sm`（14px），注释和元信息 `text-xs`（12px）；页标题可用 17–18px `font-semibold tracking-[-0.01em]`。
- 工序号、料号、单元格地址、文件名用 `font-mono text-xs`。数字列右对齐，全局已开 `tabular-nums`。中英数字混排的文本值可以用 `wrap-anywhere` 断行，避免撑破列宽。
- 控件高度：默认 `h-8`，工具栏和表格里用 `size="sm"`（h-7）。表格行 `h-9`。
- 间距：组内 `gap-2`，组间 `gap-4`，面板内边距 `p-4`。

## 表面

- 卡片：`rounded-lg border border-border bg-card`（`WorkbenchSection` 的 `surface` 已封装），不叠重阴影。只有纸面、输入框用极浅的 `--shadow-card`；浮层用 `--shadow-pop`。
- 纸面和只读表格内部用容器查询（`@container`）按自身宽度调整网格，而不是按视口断点。
- 不嵌套卡片；卡片里分区用 `Separator` 或 `border-t`。
- 圆角跟随令牌：`--radius`（0.5rem）派生；卡片和输入区最多 `rounded-lg`/`rounded-xl`，徽章用 `rounded-full`，不用 2xl 以上。品牌标识用 `BrandMark`（`apps/web/src/shell/BrandMark.tsx`，墨色方块）。

## 工作台组合

页面从 `@/components/workbench` 引入以下组合。它们只安排信息、表面和可访问名称，不发请求、不推算业务状态，也不包装纸张本身。交互仍用项目已有的 shadcn/Radix 控件。

| 组合 | 约定 |
|---|---|
| `WorkbenchPageHeader` | 每个可见工作页一个 `h1`。标题说清当前对象，`meta` 放工序号、修订等事实，`actions` 放按钮；一组至多一个默认实心按钮，其余用 `outline` / `ghost`。标题和操作按**面板宽度**换行，不能只看浏览器宽度。 |
| `WorkbenchSection` | 有名称的 `section`；标题默认 `h2`，需要下一级时用 `headingLevel={3}`。独立分区用 `surface`；已有面板、纸面旁的工具区用 `variant="plain"`，不再套白卡。 |
| `WorkbenchStatus` | 传可读的状态文字与 `tone`，不依靠色点。普通、当前、完成、待处理、阻断、复审、冲突分别用 `neutral / info / success / warning / danger / review / conflict`。静态徽章不逐条播报。 |
| `WorkbenchState` | `empty` 是没有内容，`loading` 以 `status` 播报，`error` 以 `alert` 保留错误；可把可行的下一步放进 `actions`。错误不能用「暂无数据」兜底，空态也不要冒充阻断。 |

项目设置集中项目资料、编制配置和人工签审入口。聊天中的工作表引用落到对应项目、页和单元格。已归档修订的下载和签署始终绑定修订号。

## 组件对照

| 场景 | 用 |
|---|---|
| 按钮、图标按钮 | `Button`（`size="icon-sm"` 等）；图标按钮必须有 `aria-label`，并包一层 `Tooltip` |
| 页签 | `Tabs`；画布顶部用 `<TabsList variant="line">` |
| 表格 | `Table` |
| 表单 | `Field` / `Label` / `Input` / `Textarea` / `Select` / `Switch` / `Checkbox` / `RadioGroup` |
| 确认危险操作 | `AlertDialog`；表单类弹窗用 `Dialog` |
| 菜单 | `DropdownMenu`；可搜索的选择用 `Popover` + `Command` |
| 折叠 | `Collapsible` |
| 空状态 | `Empty`（图标 + 标题，最多一个操作） |
| 读取中 | `Spinner` 或 `Skeleton` |
| 进度 | `Progress` |
| 列表行 | `Item` |
| 快捷键 | `Kbd` |
| 一次性通知 | `toast`（sonner）；需要留在原处的错误用行内 `role="alert"` |
| Agent 回复 | `components/markdown.tsx` |

## 文案

- 界面不加解释性文字：不写说明段落、提示气泡、装饰性编号。状态和错误用语义元素直接表达。
- 按钮写动作（「回传 XLSX」「确认」），不写「点击这里」。
- 错误写清是什么错，原文保留后端返回的信息。

## 图标

lucide-react，默认 `size-4`，小按钮里 `size-3.5`，不自定义 `strokeWidth`。图标只配合文字或 `aria-label` 使用，不做装饰。

## 可访问性

- 保留现有的可访问名称和角色（测试按它们查找）。
- 焦点样式用组件自带的 `focus-visible:ring`，不去掉。
- 颜色不是唯一的信号：状态同时有图标或文字。

## 工作台开发用的 skill

改前端时按上游 [shadcn/ui 开发技能](https://github.com/shadcn-ui/ui/blob/main/skills/shadcn/SKILL.md) 组合现有控件；以仓库的 [`components.json`](apps/web/components.json) 为准：Radix、Lucide、`@/components/ui`。先看本地组件的实际 API 和 `variant` / `size`，不要照另一种组件库的示例重写菜单、焦点管理或颜色。

用一个工艺工程师的任务验收组合而不是单看截图：键盘从项目设置进入资料，判断缺哪种原件，回到工作簿打开相应工序，再检查该页的配图或待处理差异。小屏在 Agent 和画布之间切换后要能找回原来的位置；加载中、缺资料、真实出错是三种状态，不能只靠颜色区别。这是**开发工作台**的技能，不给应用里的 Rebon 增加工具或文件权限；[编制 SOP 的运行时技能](docs/agent-chat.md#运行时技能与工序配图)另行维护。
