import { ArrowRight, FileSpreadsheet, FolderKanban, Layers, Paperclip, PencilLine } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Empty, EmptyContent, EmptyHeader, EmptyMedia } from "@/components/ui/empty";
import type { Route } from "../lib/route";
import type { ChatMode } from "../model/ChatMode";
import type { FolderState } from "../model/FolderState";
import type { Reference } from "../model/Reference";
import { FolderRecognition } from "../shell/FolderRecognition";
import { cn } from "@/lib/utils";
import type { Workspace } from "./labels";

type Starter = { label: string; route: Route } | { label: string; prompt: string };
export type PromptStarter = Extract<Starter, { prompt: string }>;

const SOURCES: Route = { page: "project" };
const ENGINEER = "不要代替工程师确认草稿、署名或放行。";
const WHOLE_BOOK: PromptStarter = {
  label: "编制整本 SOP 草稿",
  prompt: `请根据当前项目的受控资料和本次附件，按完整工艺路线为产线员工编制整本 SOP 草稿。逐道工序写清生产 BOM 分料与用量、操作步骤和自检要点，用核实过的 STEP 实例配局部图。保留出处，只有资料不足或需要我裁定时再问我。交付可编辑的 XLSX，独立复审这次修订并列出待核项。${ENGINEER}`,
};

/** 按项目资料和当前工序给出的下一步；空对话的起点和输入框的 / 快捷指令共用。 */
export function starterPrompts(ws: Workspace | undefined, snapshot: FolderState | undefined, focus: Reference | undefined, mode: ChatMode) {
  return nextSteps(ws, snapshot, focus, mode).filter((step): step is PromptStarter => "prompt" in step);
}

function nextSteps(ws: Workspace | undefined, snapshot: FolderState | undefined, focus: Reference | undefined, mode: ChatMode): Starter[] {
  if (!ws || ws.project.id !== ws.projectId) return [];
  const steps = contextSteps(ws, snapshot, focus, mode);
  return mode === "dispatch" ? [WHOLE_BOOK, ...steps] : steps;
}

function contextSteps(ws: Workspace, snapshot: FolderState | undefined, focus: Reference | undefined, mode: ChatMode): Starter[] {
  if (!ws.project.folder) return [{ label: "查看资料并绑定文件夹", route: SOURCES }];
  const folder = snapshot?.projectId === ws.projectId ? snapshot : undefined;
  if (!folder) return [{ label: "查看受控原件", route: SOURCES }];
  if (folder.missing) return [{ label: "查看资料并重新定位", route: SOURCES }];
  if (folder.import.kind === "running") return [{ label: "查看导入进度", route: SOURCES }];
  if (folder.import.kind === "failed") return [{ label: "查看导入错误", route: SOURCES }];
  if (mode !== "ask" && folder.import.kind === "waiting" && folder.import.missing.includes("route") &&
      folder.files.some((file) => file.assigned === "finishedSop" || (!file.assigned && file.recognized.includes("finishedSop")))) {
    return [
      { label: "按参考 SOP 的目录起草", prompt: "用项目文件夹中参考 SOP 的目录作为工序顺序，起草本项目的作业指导书。先读取目录里的工序号、名称和出处。遇到多个可能的来源，在这里让我选；只保留有依据的草稿，不继承历史签署或工艺参数。" },
      { label: "查看受控原件", route: SOURCES },
    ];
  }
  if (folder.import.kind === "waiting" || folder.truncated || folder.import.changed.length > 0) {
    const switchToAsk = mode === "ask" ? "" : "如果当前模式读取文件夹可能触发自动导入，先让我切换到问答模式，再核对。";
    return [
      { label: "查看受控原件", route: SOURCES },
      { label: "核对 STEP、BOM 和工艺路线",
        prompt: `只检查当前项目的受控 STEP、生产 BOM 和工艺路线，列出缺失、重复、用途不明或归档后改动的原件。${switchToAsk}不指认用途，不更改或导入文件。` },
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
  if (mode === "ask") {
    return [{
      label: operation ? `核对工序 ${operation.code}` : "核对现有工序",
      prompt: `按${scope}只读核对已记录的步骤、用料和配图出处，列出缺少或待人工核对的项目。不要改草稿、出图或生成修订。`,
    }];
  }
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

export function ChatStarters({ workspace, folder, focus, mode, draft, opened, canEdit, onCompose, onFill, onNavigate, onPickWorkbook }: {
  workspace?: Workspace;
  folder?: FolderState;
  focus?: Reference;
  mode: ChatMode;
  draft: string;
  opened: boolean;
  canEdit: boolean;
  onCompose: () => void;
  onFill: (prompt: string) => void;
  onNavigate: (route: Route) => void;
  onPickWorkbook?: () => void;
}) {
  const steps = nextSteps(workspace, folder, focus, mode).filter((step) => canEdit || "route" in step);
  return (
    <Empty role="region" aria-label="对话起点"
      className="w-full max-w-[34rem] flex-none items-stretch gap-5 border-0 p-4 text-left text-wrap">
      <EmptyHeader className="max-w-none min-w-0 flex-row items-center gap-3">
        <EmptyMedia variant="icon" className="mb-0 size-9! rounded-lg border border-border bg-background text-foreground shadow-[var(--shadow-card)] [&_svg:not([class*='size-'])]:size-4!">
          <Layers aria-hidden="true" />
        </EmptyMedia>
        <div className="min-w-0">
          <h3 className="text-[18px] font-semibold tracking-[-0.01em]">{opened ? "还没有消息" : "开始新对话"}</h3>
          <p className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
            <FolderKanban aria-hidden="true" className="size-3.5 shrink-0" />
            <span className="wrap-anywhere">{workspace?.project.name ?? "未归项目"}</span>
          </p>
        </div>
      </EmptyHeader>
      {workspace && folder && workspace.projectId === folder.projectId && <FolderRecognition project={workspace.project} state={folder} />}
      {(steps.length > 0 || canEdit || onPickWorkbook) && (
        <EmptyContent className="max-w-none items-stretch gap-2.5 border-t border-border pt-4 text-left text-wrap">
          <div className="grid min-w-0 gap-2 @min-[24rem]/agent:grid-cols-2">
            {steps.map((step, index) => {
              const disabled = "prompt" in step && draft.length > 0;
              const Icon = "route" in step ? FolderKanban : step === WHOLE_BOOK ? FileSpreadsheet : PencilLine;
              return (
                <Button type="button" key={step.label} variant="default" disabled={disabled}
                  onClick={() => "prompt" in step ? onFill(step.prompt) : onNavigate(step.route)}
                  className={cn("group h-auto min-h-11 w-full justify-start gap-2.5 rounded-lg border border-border bg-background px-3 py-2 text-left text-[13px] font-medium whitespace-normal text-foreground shadow-none transition-colors hover:border-border hover:bg-muted/60 hover:text-foreground disabled:opacity-50")}>
                  <span className="grid size-7 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground transition-colors group-hover:bg-background group-hover:text-foreground">
                    <Icon className="size-3.5" />
                  </span>
                  <span className="min-w-0 flex-1 wrap-anywhere">{step.label}</span>
                  {"route" in step && <ArrowRight data-icon="inline-end" className="text-muted-foreground transition-transform group-hover:translate-x-0.5" />}
                </Button>
              );
            })}
            {!workspace && onPickWorkbook && (
              <Button type="button" onClick={onPickWorkbook} className="h-auto min-h-11 justify-start gap-2.5 rounded-lg px-3 py-2 text-[13px]">
                <Paperclip data-icon="inline-start" />添加项目资料
              </Button>
            )}
            {!steps.length && canEdit && (
              <Button type="button" variant={onPickWorkbook ? "outline" : "default"} onClick={onCompose} className="h-auto min-h-11 justify-start gap-2.5 rounded-lg px-3 py-2 text-[13px]">
                <PencilLine data-icon="inline-start" />撰写消息
              </Button>
            )}
          </div>
          {onPickWorkbook && (
            <Button type="button" variant="ghost" size="sm" className="-ml-2 h-auto min-h-7 self-start py-1 text-xs whitespace-normal text-muted-foreground" onClick={onPickWorkbook}>
              <FileSpreadsheet data-icon="inline-start" />选取成品 SOP 抽取版式
            </Button>
          )}
        </EmptyContent>
      )}
    </Empty>
  );
}
