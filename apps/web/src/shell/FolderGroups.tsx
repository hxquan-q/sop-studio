import {
  AlertTriangle, Box, Check, FileSpreadsheet, FileText, FolderX, LoaderCircle, OctagonX, RotateCcw, Upload,
  type LucideIcon,
} from "lucide-react";
import { useRef, useState, type DragEvent } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  SidebarGroup, SidebarGroupAction, SidebarGroupContent, SidebarGroupLabel, SidebarMenu, SidebarMenuButton, SidebarMenuItem,
} from "@/components/ui/sidebar";
import { cn } from "@/lib/utils";
import type { FileRole } from "../model/FileRole";
import type { FolderFile } from "../model/FolderFile";
import type { FolderState } from "../model/FolderState";
import type { FolderView } from "./useFolder";

export const roleLabels: Record<FileRole, string> = {
  route: "路线",
  bom: "BOM",
  step: "STEP",
  assembly: "实例清单",
  finishedSop: "成品 SOP",
  revision: "修订",
};

const ASSIGNABLE: FileRole[] = ["route", "bom", "step", "assembly", "finishedSop"];

/** 在输出子文件夹里的文件。 */
function isOutput(state: FolderState, file: FolderFile) {
  return file.path.startsWith(`${state.outputDir}/`);
}

function fileIcon(path: string): LucideIcon {
  if (/\.(xlsx?|xlsm|csv)$/i.test(path)) return FileSpreadsheet;
  if (/\.(step|stp|json)$/i.test(path)) return Box;
  return FileText;
}

/** 文件在用的用处：指认优先，否则是唯一识别出的那个；认出几种又没指认时为空。 */
function fileRole(file: FolderFile): FileRole | undefined {
  return file.assigned ?? (file.recognized.length === 1 ? file.recognized[0] : undefined);
}

function RoleTag({ file }: { file: FolderFile }) {
  const role = fileRole(file);
  const ambiguous = !file.assigned && file.recognized.length > 1;
  if (!role && !ambiguous) return null;
  return (
    <Badge variant="outline" className={cn("ml-auto shrink-0",
      ambiguous ? "bg-warning-soft text-warning" : file.assigned ? "bg-primary-soft text-primary" : "text-muted-foreground")}>
      {ambiguous ? "待指认" : role && roleLabels[role]}
    </Badge>
  );
}

/** 导入现状：缺什么、在做哪一步、为什么失败。 */
function ImportStatus({ state, folder }: { state: FolderState; folder: FolderView }) {
  const status = state.import;
  const line = (icon: LucideIcon, text: string, tone: string, spin = false) => {
    const C = icon;
    return (
      <p className={cn("flex items-start gap-2 px-2 py-1 text-xs", tone)}>
        <C className={cn("mt-px size-3.5 shrink-0", spin && "animate-spin")} />
        <span className="min-w-0 break-words">{text}</span>
      </p>
    );
  };
  switch (status.kind) {
    case "waiting":
      return (
        <div role="status" className="flex flex-col">
          {status.missing.length > 0 && line(AlertTriangle, `缺 ${status.missing.map((r) => roleLabels[r]).join("、")}`, "text-warning")}
          {status.duplicated.length > 0 && line(AlertTriangle, `${status.duplicated.map((r) => roleLabels[r]).join("、")} 有多份`, "text-warning")}
          {status.ambiguous.length > 0 && line(AlertTriangle, `${status.ambiguous.length} 份文件待指认用处`, "text-warning")}
        </div>
      );
    case "running":
      return <div role="status">{line(LoaderCircle, status.stage, "text-primary", true)}</div>;
    case "failed":
      return (
        <div role="alert" className="flex items-start gap-1">
          {line(OctagonX, status.reason, "flex-1 text-destructive")}
          <Tooltip>
            <TooltipTrigger asChild>
              <Button size="icon-xs" variant="ghost" aria-label="重新导入" disabled={folder.busy} onClick={folder.importNow}>
                <RotateCcw />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="right">重新导入</TooltipContent>
          </Tooltip>
        </div>
      );
    case "imported":
      return status.changed.length > 0
        ? <div role="status">{line(AlertTriangle, `导入后有 ${status.changed.length} 份原件改动`, "text-warning")}</div>
        : null;
  }
}

/** 项目栏里的「原件」：文件夹里的资料、用处和导入现状；可以拖进或选文件放进文件夹。 */
export function FolderSources({ folder, onRelocate }: { folder: FolderView; onRelocate: (opener?: HTMLElement) => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const { state } = folder;

  if (!state) {
    return folder.error
      ? <p role="alert" className="px-4 py-2 text-xs break-all text-destructive">{folder.error}</p>
      : null;
  }

  if (state.missing) {
    return (
      <SidebarGroup>
        <div role="alert" className="flex flex-col gap-2 rounded-md bg-warning-soft p-2 text-xs text-warning">
          <span className="flex items-center gap-2 font-medium"><FolderX className="size-3.5" />文件夹不在原位置</span>
          <code className="font-mono break-all text-foreground/70">{state.folder}</code>
          <Button size="xs" variant="outline" className="self-start bg-background" onClick={(event) => onRelocate(event.currentTarget)}>重新定位</Button>
        </div>
      </SidebarGroup>
    );
  }

  const sources = state.files.filter((f) => !isOutput(state, f));

  const drop = {
    onDragOver: (e: DragEvent) => {
      if (!e.dataTransfer.types.includes("Files")) return;
      e.preventDefault();
      setDragging(true);
    },
    onDragLeave: () => setDragging(false),
    onDrop: (e: DragEvent) => {
      if (!e.dataTransfer.files.length) return;
      e.preventDefault();
      setDragging(false);
      folder.upload([...e.dataTransfer.files]);
    },
  };

  return (
    <SidebarGroup {...drop} className={cn("rounded-md transition-colors", dragging && "bg-primary-soft ring-1 ring-primary/40")}>
      <SidebarGroupLabel>原件</SidebarGroupLabel>
      <Tooltip>
        <TooltipTrigger asChild>
          <SidebarGroupAction aria-label="上传到项目文件夹" disabled={folder.busy} onClick={() => input.current?.click()}>
            <Upload />
          </SidebarGroupAction>
        </TooltipTrigger>
        <TooltipContent side="right">上传到项目文件夹</TooltipContent>
      </Tooltip>
      <input ref={input} type="file" multiple hidden aria-label="添加文件到项目文件夹" onChange={(e) => {
        const files = [...(e.currentTarget.files ?? [])];
        e.currentTarget.value = "";
        if (files.length) folder.upload(files);
      }} />
      <SidebarGroupContent>
        <ImportStatus state={state} folder={folder} />
        {folder.error && <p role="alert" className="px-2 py-1 text-xs break-all text-destructive">{folder.error}</p>}
        <SidebarMenu>
          {sources.map((file) => {
            const C = fileIcon(file.path);
            const role = fileRole(file);
            const stale = file.source === "changed";
            return (
              <SidebarMenuItem key={file.path}>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <SidebarMenuButton title={file.path} className="data-[state=open]:bg-sidebar-accent">
                      <C className="text-muted-foreground" />
                      <span className="truncate">{file.path}</span>
                      {stale && <span role="img" aria-label="导入后改动过" className="size-1.5 shrink-0 rounded-full bg-warning" />}
                      <RoleTag file={file} />
                    </SidebarMenuButton>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent side="right" align="start" className="w-44">
                    <DropdownMenuLabel>用作</DropdownMenuLabel>
                    {ASSIGNABLE.map((r) => (
                      <DropdownMenuItem key={r} disabled={folder.busy} onSelect={() => folder.assign(file.path, r)}>
                        {roleLabels[r]}
                        {role === r && <Check className="ml-auto" />}
                      </DropdownMenuItem>
                    ))}
                    {file.assigned && (
                      <>
                        <DropdownMenuSeparator />
                        <DropdownMenuItem disabled={folder.busy} onSelect={() => folder.assign(file.path, null)}>按内容识别</DropdownMenuItem>
                      </>
                    )}
                  </DropdownMenuContent>
                </DropdownMenu>
              </SidebarMenuItem>
            );
          })}
        </SidebarMenu>
        {folder.busy && (
          <p className="flex items-center gap-2 px-2 py-1 text-xs text-muted-foreground">
            <LoaderCircle className="size-3.5 animate-spin" />处理中
          </p>
        )}
        {state.truncated && <p className="px-2 py-1 text-xs text-muted-foreground">未列全</p>}
      </SidebarGroupContent>
    </SidebarGroup>
  );
}

/** 项目栏里的「输出」：生成时写进文件夹的工作簿。 */
export function FolderOutputs({ state }: { state?: FolderState }) {
  const outputs = state ? state.files.filter((f) => isOutput(state, f)) : [];
  if (!state || !outputs.length) return null;
  return (
    <SidebarGroup>
      <SidebarGroupLabel>输出</SidebarGroupLabel>
      <SidebarGroupContent>
        <SidebarMenu>
          {outputs.map((file) => (
            <SidebarMenuItem key={file.path} title={file.path}
              className="flex h-8 items-center gap-2 px-2 text-sm [&>svg]:size-4 [&>svg]:shrink-0">
              <FileSpreadsheet className="text-muted-foreground" />
              <span className="truncate">{file.path.slice(state.outputDir.length + 1)}</span>
            </SidebarMenuItem>
          ))}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}
