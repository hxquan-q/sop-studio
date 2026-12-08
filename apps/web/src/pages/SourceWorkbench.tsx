import { Box, Check, ChevronDown, File, FolderOpen, ListOrdered, RotateCcw, Search, Table2, Upload } from "lucide-react";
import { useRef, useState, type DragEvent } from "react";
import { WorkbenchSection, WorkbenchStatus } from "@/components/workbench";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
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
const SOURCE_STATUS: Record<SourceStatus, [string, "success" | "warning" | "info" | "neutral"]> = {
  current: ["已归档", "success"],
  changed: ["已改动", "warning"],
  recognized: ["已识别", "info"],
  missing: ["缺少", "warning"],
  duplicated: ["有多份", "warning"],
  unlisted: ["未列出", "neutral"],
};

function FolderStatus({ state }: { state: FolderState }) {
  if (state.missing) return <WorkbenchStatus tone="warning">文件夹不在原位置</WorkbenchStatus>;
  const status = state.import;
  if (status.kind === "running") return <WorkbenchStatus tone="info">正在导入</WorkbenchStatus>;
  if (status.kind === "failed") return <WorkbenchStatus tone="danger">导入失败</WorkbenchStatus>;
  if (status.kind === "imported") return status.changed.length
    ? <WorkbenchStatus tone="warning">原件有改动</WorkbenchStatus>
    : <WorkbenchStatus tone="success">已导入</WorkbenchStatus>;
  return <WorkbenchStatus tone="warning">等待导入</WorkbenchStatus>;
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

type SourceGroup = (typeof requiredSources)[number];
function FolderFiles({ state, folder, disabled, scope, clearScope }: {
  state: FolderState; folder: FolderView; disabled: boolean; scope: SourceGroup | null; clearScope: () => void;
}) {
  const files = state.files.filter((file) => !isOutput(state, file));
  const waiting = state.import.kind === "waiting" ? state.import : undefined;
  const [open, setOpen] = useState(Boolean(scope || waiting?.duplicated.length || waiting?.ambiguous.length));
  const [search, setSearch] = useState("");
  const [attentionOnly, setAttentionOnly] = useState(false);
  const [limit, setLimit] = useState(12);
  const attention = new Set(waiting?.ambiguous);
  for (const file of files) {
    const role = fileRole(file);
    if (file.source === "changed" || (role && waiting?.duplicated.includes(role))) attention.add(file.path);
  }
  const needle = search.trim().toLocaleLowerCase();
  const matches = files.filter((file) => {
    const roles = file.assigned ? [file.assigned] : file.recognized;
    return (!scope || roles.some((role) => scope.roles.some((candidate) => candidate === role))) &&
      (!attentionOnly || attention.has(file.path)) && (!needle || file.path.toLocaleLowerCase().includes(needle));
  });
  return (
    <Collapsible open={open} onOpenChange={setOpen} className="group/files border-t">
      <CollapsibleTrigger asChild>
        <Button variant="ghost" className="w-full justify-start rounded-none px-3 @min-[40rem]/canvas:px-4">
          项目文件 <span className="text-xs text-muted-foreground">{files.length}</span>
          {attention.size > 0 && <WorkbenchStatus tone="warning">待核对 {attention.size}</WorkbenchStatus>}
          <ChevronDown className="ml-auto group-data-[state=open]/files:rotate-180" data-icon="inline-end" />
        </Button>
      </CollapsibleTrigger>
      <CollapsibleContent>
        {files.length > 0 && <div className="flex flex-wrap items-center gap-2 border-y bg-muted/35 px-3 py-2">
          <label className="relative min-w-32 flex-1 @min-[40rem]/canvas:max-w-xs">
            <Search aria-hidden="true" className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
            <Input aria-label="按文件名或路径查找" placeholder="按文件名或路径查找" className="h-8 pl-8" value={search}
              onChange={(event) => { setSearch(event.target.value); setLimit(12); }} />
          </label>
          {scope && <Button variant="secondary" size="sm" onClick={clearScope} aria-label={`清除类别筛选：${scope.label}`}>{scope.label} ×</Button>}
          {(attention.size > 0 || attentionOnly) && <Button variant={attentionOnly ? "secondary" : "outline"} size="sm"
            aria-pressed={attentionOnly} onClick={() => { setAttentionOnly(!attentionOnly); setLimit(12); }}>
            只看待核对
          </Button>}
        </div>}
        {matches.length ? (
          <Table aria-label="项目文件">
            <TableHeader><TableRow>
              <TableHead scope="col">文件</TableHead><TableHead scope="col" className="w-28">用途</TableHead>
            </TableRow></TableHeader>
            <TableBody>
              {matches.slice(0, limit).map((file) => (
                <TableRow key={file.path}>
                  <TableCell className="w-full max-w-0 whitespace-normal">
                    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                      <File aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
                      <code className="min-w-0 flex-1 wrap-anywhere text-xs">{file.path}</code>
                      {file.source === "changed" && <WorkbenchStatus tone="warning">已改动</WorkbenchStatus>}
                      {waiting?.ambiguous.includes(file.path) && <WorkbenchStatus tone="warning">用途不明确</WorkbenchStatus>}
                      {waiting?.duplicated.some((role) => fileRole(file) === role) && <WorkbenchStatus tone="warning">用途重复</WorkbenchStatus>}
                    </div>
                  </TableCell>
                  <TableCell><FileRoleMenu file={file} assign={folder.assign} disabled={disabled} /></TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        ) : <p className="px-4 py-3 text-sm text-muted-foreground">{files.length ? "没有匹配的文件" : "没有源文件"}</p>}
        {matches.length > limit && <Button variant="ghost" size="sm" className="mx-3 mb-2" onClick={() => setLimit(limit + 12)}>
          显示更多文件（{limit} / {matches.length}）
        </Button>}
      </CollapsibleContent>
    </Collapsible>
  );
}

export function SourceWorkbench({ folder, archived, onRelocate, disabled }: {
  folder?: FolderView; archived: boolean; onRelocate: () => void; disabled: boolean;
}) {
  const picker = useRef<HTMLInputElement>(null);
  const [scope, setScope] = useState<SourceGroup | null>(null);
  const [openRequest, setOpenRequest] = useState(0);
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
    <div onDragOver={dragOver} onDragLeave={dragLeave} onDrop={drop} className={cn(dragging && "rounded-lg outline-2 outline-primary")}>
      <WorkbenchSection title="受控原件" className="overflow-hidden" bodyClassName="-mx-4 -mb-4" meta={state ? <FolderStatus state={state} />
        : !folder ? <WorkbenchStatus tone={archived ? "success" : "neutral"}>{archived ? "已归档" : "未绑定文件夹"}</WorkbenchStatus> : undefined}
        actions={<>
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
        </>}>
      {available && state && (
          <ul aria-label="所需原件" className="grid min-w-0 divide-y border-t @min-[46rem]/canvas:grid-cols-3 @min-[46rem]/canvas:divide-x @min-[46rem]/canvas:divide-y-0">
            {requiredSources.map((group, index) => {
              const { label, roles } = group;
              const entry = sourceStatus(state, roles);
              const [text, tone] = SOURCE_STATUS[entry.status];
              const Icon = SOURCE_ICONS[index] ?? File;
              return <li key={label} className="flex min-w-0 flex-col gap-1.5 px-4 py-3">
                <div className="flex flex-wrap items-center gap-2">
                  <Icon aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
                  <span className="mr-auto text-sm font-semibold">{label}</span><WorkbenchStatus tone={tone}>{text}</WorkbenchStatus>
                </div>
                {entry.files[0] ? <button type="button"
                  className="truncate rounded-sm text-left text-xs text-primary underline-offset-2 hover:underline focus-visible:ring-2 focus-visible:ring-ring"
                  aria-label={`查看原件：${label}`} title={entry.files.map((file) => file.path).join("、")}
                  onClick={() => { setScope(group); setOpenRequest((n) => n + 1); }}>
                  <code>{entry.files[0].path}</code>{entry.files.length > 1 && ` 等 ${entry.files.length} 份`}
                </button> : <p className="text-xs text-muted-foreground">{roles.map((role) => roleLabels[role]).join(" / ")}</p>}
              </li>;
            })}
          </ul>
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
      {available && state && folder && <FolderFiles key={openRequest} state={state} folder={folder} disabled={locked}
        scope={scope} clearScope={() => setScope(null)} />}
      </WorkbenchSection>
    </div>
  );
}
