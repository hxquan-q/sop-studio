import { ArrowRight, FileSpreadsheet, PencilLine } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { Route } from "../lib/route";
import type { FolderState } from "../model/FolderState";
import type { Reference } from "../model/Reference";
import type { Workspace } from "./labels";

type Starter = { label: string; route: Route } | { label: string; prompt: string };

const SOURCES: Route = { page: "project" };
const ENGINEER = "不要代替工程师确认草稿、署名或放行。";

function nextSteps(ws: Workspace | undefined, snapshot: FolderState | undefined, focus: Reference | undefined): Starter[] {
  if (!ws) return [{ label: "查看项目资料", route: SOURCES }];
  if (!ws.project.folder) return [{ label: "查看资料并绑定文件夹", route: SOURCES }];
  const folder = snapshot?.projectId === ws.projectId ? snapshot : undefined;
  if (!folder) return [{ label: "查看受控原件", route: SOURCES }];
  if (folder.missing) return [{ label: "查看资料并重新定位", route: SOURCES }];
  if (folder.import.kind === "running") return [{ label: "查看导入进度", route: SOURCES }];
  if (folder.import.kind === "failed") return [{ label: "查看导入错误", route: SOURCES }];
  if (folder.import.kind === "waiting" || folder.truncated || folder.import.changed.length > 0) {
    return [
      { label: "查看受控原件", route: SOURCES },
      { label: "核对 STEP、BOM 和工艺路线",
        prompt: "只检查当前项目的受控 STEP、生产 BOM 和工艺路线，列出缺失、重复、用途不明或归档后改动的原件。如果当前模式读取文件夹可能触发自动导入，先让我切换到问答模式，再核对。不指认用途，不更改或导入文件。" },
    ];
  }
  if (ws.project.route.length === 0 || ws.pages.length === 0) {
    return [{ label: "查看工艺路线", route: SOURCES }];
  }

  const operation = focus?.kind === "operation" ? ws.project.route.find(({ id }) => id === focus.operationId) : undefined;
  if (operation && !ws.pages.some((page) => page.operationId === operation.id)) {
    return [{ label: "查看该工序", route: { page: "operation", operationId: operation.id } }];
  }
  const scope = operation ? `工序编号 ${JSON.stringify(operation.code)}` : "本项目的工艺路线";
  return [
    {
      label: operation ? `起草工序 ${operation.code}` : "按工序编制 SOP 草稿",
      prompt: `先核对受控装配几何（STEP 或归档实例清单）、生产 BOM 和工艺路线，按${scope}起草工序分料和正文。有 STEP 且工序的投料实例已核对时才用 SolidCraft 出图。每项保留出处，缺证据先列出来。生成的改动只存草稿。${ENGINEER}`,
    },
    {
      label: "生成 XLSX 与独立复审",
      prompt: `先检查工序页和受控资料。如果具备条件，生成可在 Excel 编辑的 SOP 工作簿并发起独立复审；列出修订号、问题和待工程师处理的事项。条件不具备就列出缺项。${ENGINEER}`,
    },
  ];
}

export function ChatStarters({ workspace, folder, focus, draft, onFill, onNavigate, onPickWorkbook }: {
  workspace?: Workspace;
  folder?: FolderState;
  focus?: Reference;
  draft: string;
  onFill: (prompt: string) => void;
  onNavigate: (route: Route) => void;
  onPickWorkbook: () => void;
}) {
  return (
    <div className="flex w-full max-w-md flex-col gap-3 px-3 @min-[28rem]/agent:px-4">
      <h3 className="px-0.5 text-sm font-semibold">新对话</h3>
      <div className="flex flex-col gap-1.5">
        {nextSteps(workspace, folder, focus).map((step) => (
          <Button type="button" key={step.label} variant="outline" disabled={"prompt" in step && draft.length > 0}
            onClick={() => "prompt" in step ? onFill(step.prompt) : onNavigate(step.route)}
            className="h-auto min-h-8 w-full justify-between px-2.5 py-1.5 text-left whitespace-normal">
            <span className="min-w-0">{step.label}</span>
            {"prompt" in step ? <PencilLine data-icon="inline-end" className="text-muted-foreground" />
              : <ArrowRight data-icon="inline-end" className="text-muted-foreground" />}
          </Button>
        ))}
        <Button type="button" variant="ghost" size="sm" className="justify-start" onClick={onPickWorkbook}>
          <FileSpreadsheet data-icon="inline-start" />选取成品 SOP 抽取版式
        </Button>
      </div>
    </div>
  );
}
