import { Box, Check, ChevronDown, File, FolderOpen, ListOrdered, RotateCcw, Table2, Upload } from "lucide-react";
import { useId, useRef, useState, type DragEvent } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Empty, EmptyHeader, EmptyTitle } from "@/components/ui/empty";
import { Item, ItemActions, ItemContent, ItemMedia, ItemTitle } from "@/components/ui/item";
import { Separator } from "@/components/ui/separator";
import { Spinner } from "@/components/ui/spinner";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { fileRole, isOutput, requiredSources, roleLabels, sourceStatus, type SourceStatus } from "@/lib/folder";
import { cn } from "@/lib/utils";
import type { FileRole } from "../model/FileRole";
import type { FolderFile } from "../model/FolderFile";
import type { FolderState } from "../model/FolderState";
import type { FolderView } from "../shell/useFolder";

const ASSIGNABLE: FileRole[] = ["step", "assembly", "bom", "route", "finishedSop"];
const SOURCE_ICONS = [Box, Table2, ListOrdered];
const SOURCE_STATUS: Record<SourceStatus, [string, string]> = {
  current: ["已归档", "bg-success-soft text-success"],
  changed: ["已改动", "bg-warning-soft text-warning"],
  recognized: ["已识别", "bg-primary-soft text-primary"],
  missing: ["缺少", "bg-warning-soft text-warning"],
  duplicated: ["有多份", "bg-warning-soft text-warning"],
  unlisted: ["未列出", "text-muted-foreground"],
};

function FolderStatus({ state }: { state: FolderState }) {
  if (state.missing) return <Badge variant="outline" className="bg-warning-soft text-warning">文件夹不在原位置</Badge>;
  const status = state.import;
  if (status.kind === "running") return <Badge variant="outline" className="bg-primary-soft text-primary">正在导入</Badge>;
  if (status.kind === "failed") return <Badge variant="outline" className="bg-destructive-soft text-destructive">导入失败</Badge>;
  if (status.kind === "imported") return status.changed.length
    ? <Badge variant="outline" className="bg-warning-soft text-warning">原件有改动</Badge>
    : <Badge variant="outline" className="bg-success-soft text-success">已导入</Badge>;
  return <Badge variant="outline" className="bg-warning-soft text-warning">等待导入</Badge>;
}

function FileRoleMenu({ file, disabled, assign }: { file: FolderFile; disabled: boolean; assign: FolderView["assign"] }) {
  const role = fileRole(file);
  const ambiguous = !file.assigned && file.recognized.length > 1;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="sm" variant="outline" disabled={disabled} aria-label={`指定 ${file.path} 的用途`}>
          {ambiguous ? "待指认" : role ? roleLabels[role] : "未识别"}
          <ChevronDown data-icon="inline-end" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-40">
        <DropdownMenuLabel>用作</DropdownMenuLabel>
        <DropdownMenuGroup>
          {ASSIGNABLE.map((candidate) => (
            <DropdownMenuItem key={candidate} onSelect={() => assign(file.path, candidate)}>
              {roleLabels[candidate]}{role === candidate && <Check className="ml-auto" />}
            </DropdownMenuItem>
          ))}
        </DropdownMenuGroup>
        {file.assigned && <>
          <DropdownMenuSeparator />
          <DropdownMenuGroup>
            <DropdownMenuItem onSelect={() => assign(file.path, null)}>按内容识别</DropdownMenuItem>
          </DropdownMenuGroup>
        </>}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function FolderFiles({ state, folder, disabled }: { state: FolderState; folder: FolderView; disabled: boolean }) {
  const files = state.files.filter((file) => !isOutput(state, file));
  const waiting = state.import.kind === "waiting" ? state.import : undefined;
  return (
    <Collapsible defaultOpen={Boolean(waiting?.duplicated.length || waiting?.ambiguous.length)} className="group/files">
      <Separator />
      <CollapsibleTrigger asChild>
        <Button variant="ghost" className="w-full justify-start rounded-none px-3 @min-[40rem]/canvas:px-4">
          项目文件 <span className="text-xs text-muted-foreground">{files.length}</span>
          {!!waiting?.ambiguous.length && <Badge variant="outline" className="bg-warning-soft text-warning">待指认 {waiting.ambiguous.length}</Badge>}
          <ChevronDown className="ml-auto group-data-[state=open]/files:rotate-180" data-icon="inline-end" />
        </Button>
      </CollapsibleTrigger>
      <CollapsibleContent>
        {files.length ? (
          <Table aria-label="项目文件">
            <TableHeader>
              <TableRow>
                <TableHead scope="col">文件</TableHead>
                <TableHead scope="col" className="w-28">用途</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {files.map((file) => (
                <TableRow key={file.path}>
                  <TableCell className="w-full max-w-0">
                    <div className="flex min-w-0 items-center gap-2">
                      <File aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
                      <code className="min-w-0 truncate text-xs" title={file.path}>{file.path}</code>
                      {file.source === "changed" && <Badge variant="outline" className="bg-warning-soft text-warning">已改动</Badge>}
                    </div>
                  </TableCell>
                  <TableCell><FileRoleMenu file={file} assign={folder.assign} disabled={disabled} /></TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        ) : (
          <Empty className="min-h-0 p-3 md:p-3">
            <EmptyHeader><EmptyTitle>没有源文件</EmptyTitle></EmptyHeader>
          </Empty>
        )}
      </CollapsibleContent>
    </Collapsible>
  );
}

export function SourceWorkbench({ folder, archived, onRelocate, disabled }: {
  folder?: FolderView; archived: boolean; onRelocate: () => void; disabled: boolean;
}) {
  const id = useId();
  const picker = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);
  const state = folder?.state;
  const status = state?.import;
  const available = Boolean(state && !state.missing);
  const locked = disabled || !available || Boolean(folder?.busy) || status?.kind === "running";

  function dragOver(event: DragEvent<HTMLElement>) {
    if (!event.dataTransfer.types.includes("Files")) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = locked ? "none" : "copy";
    setDragging(!locked);
  }
  function dragLeave(event: DragEvent<HTMLElement>) {
    if (!(event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) setDragging(false);
  }
  function drop(event: DragEvent<HTMLElement>) {
    if (!event.dataTransfer.files.length) return;
    event.preventDefault();
    setDragging(false);
    if (!locked) folder?.upload([...event.dataTransfer.files]);
  }

  return (
    <section aria-labelledby={id} onDragOver={dragOver} onDragLeave={dragLeave} onDrop={drop}
      className={cn("rounded-lg border bg-card transition-colors", dragging && "border-primary bg-primary-soft")}>
      <header className="flex flex-wrap items-center justify-between gap-2 px-3 py-2.5 @min-[40rem]/canvas:px-4">
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <h2 id={id} className="text-sm font-semibold">受控原件</h2>
          {state ? <FolderStatus state={state} />
            : !folder ? <Badge variant="outline" className={archived ? "bg-success-soft text-success" : "text-muted-foreground"}>
              {archived ? "已归档" : "未绑定文件夹"}
            </Badge> : null}
        </div>
        {available && folder ? (
          <div className="ml-auto flex flex-wrap items-center gap-1.5">
            <Tooltip>
              <TooltipTrigger asChild>
                <Button size="icon-sm" variant="ghost" aria-label="重新扫描项目文件"
                  onClick={folder.reload} disabled={locked}><RotateCcw /></Button>
              </TooltipTrigger>
              <TooltipContent>重新扫描项目文件</TooltipContent>
            </Tooltip>
            <Button size="sm" variant={status?.kind === "waiting" ? "default" : "outline"} onClick={() => picker.current?.click()} disabled={locked}>
              <Upload data-icon="inline-start" />添加原件
            </Button>
          </div>
        ) : !folder || state?.missing ? (
          <Button size="sm" variant="outline" disabled={disabled} onClick={onRelocate}>
            <FolderOpen data-icon="inline-start" />{state?.missing ? "重新定位" : "绑定文件夹"}
          </Button>
        ) : null}
        <input ref={picker} type="file" multiple hidden aria-label="添加受控原件" onChange={(event) => {
          const files = [...(event.currentTarget.files ?? [])];
          event.currentTarget.value = "";
          if (!locked && files.length) folder?.upload(files);
        }} />
      </header>
      {available && state && (
        <>
          <Separator />
          <div role="list" className="grid divide-y @min-[40rem]/canvas:grid-cols-3 @min-[40rem]/canvas:divide-x @min-[40rem]/canvas:divide-y-0">
            {requiredSources.map(({ label, roles }, index) => {
              const entry = sourceStatus(state, roles);
              const [text, tone] = SOURCE_STATUS[entry.status];
              const Icon = SOURCE_ICONS[index] ?? File;
              return (
                <Item key={label} size="sm" role="listitem" className="min-w-0 flex-nowrap rounded-none border-0">
                  <ItemMedia variant="icon" className="text-muted-foreground"><Icon aria-hidden="true" /></ItemMedia>
                  <ItemContent className="min-w-0">
                    <ItemTitle>{label}</ItemTitle>
                    <code className="truncate text-xs text-muted-foreground" title={entry.files.map((file) => file.path).join("、")}>
                      {entry.files[0]?.path ?? roles.map((role) => roleLabels[role]).join(" / ")}
                    </code>
                  </ItemContent>
                  <ItemActions><Badge variant="outline" className={tone}>{text}</Badge></ItemActions>
                </Item>
              );
            })}
          </div>
        </>
      )}
      {folder && !state && !folder.error && (
        <div role="status" className="flex items-center gap-2 px-3 pb-3 text-sm text-muted-foreground @min-[40rem]/canvas:px-4">
          <Spinner aria-hidden="true" />读取项目文件
        </div>
      )}
      {(folder?.error || status?.kind === "failed" || (available && (state?.truncated || status?.kind === "running" ||
        folder?.busy || (status?.kind === "imported" && status.changed.length > 0)))) && (
        <>
          <Separator />
          <div className="flex flex-col gap-2 px-3 py-2.5 text-sm @min-[40rem]/canvas:px-4">
            {folder?.error && <div className="flex flex-wrap items-center justify-between gap-2">
              <p role="alert" className="min-w-0 wrap-anywhere text-destructive">{folder.error}</p>
              {!state && <Button variant="outline" size="sm" onClick={folder.reload}>重新读取</Button>}
            </div>}
            {available && state?.truncated && <p role="status" className="text-warning">项目文件未列全</p>}
            {available && folder?.busy && <p role="status" className="flex items-center gap-2 text-muted-foreground"><Spinner aria-hidden="true" />正在处理文件</p>}
            {available && status?.kind === "running" && <p role="status" className="flex items-center gap-2 text-primary"><Spinner aria-hidden="true" />{status.stage}</p>}
            {status?.kind === "failed" && <div className="flex flex-wrap items-center justify-between gap-2">
              <p role="alert" className="min-w-0 wrap-anywhere text-destructive">{status.reason}</p>
              {available && folder && <Button size="sm" variant="outline" disabled={locked} onClick={folder.importNow}>
                <RotateCcw data-icon="inline-start" />重新导入
              </Button>}
            </div>}
            {available && status?.kind === "imported" && status.changed.length > 0 && <div role="status" className="flex flex-wrap items-baseline gap-2 text-warning">
              <span>归档后改动或缺失</span>
              <code className="min-w-0 text-xs wrap-anywhere">{status.changed.join("、")}</code>
            </div>}
          </div>
        </>
      )}
      {available && state && folder && <FolderFiles state={state} folder={folder} disabled={locked} />}
    </section>
  );
}
