import { Box, Check, ChevronDown, File, FileSpreadsheet, ListOrdered, Search, Table2 } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { fileRole, isOutput, requiredSources, roleLabels, sourceStatus, type SourceStatus } from "@/lib/folder";
import type { FileRole } from "../model/FileRole";
import type { FolderFile } from "../model/FolderFile";
import type { FolderState } from "../model/FolderState";
import type { ReferenceImportDecision } from "../model/ReferenceImportDecision";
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


const PAGE_SIZE = 12;
const REFERENCE = { label: "参考版式", roles: ["finishedSop"] } as const;
type SourceGroup = (typeof requiredSources)[number] | typeof REFERENCE;

const referenceDecisionLabels: Record<ReferenceImportDecision, string> = {
  layoutOnly: "仅用于匹配版式",
  notUsed: "未使用参考",
  omittedByEngineer: "工程师已排除参考",
};

function ReferenceScope({ count, decision, unverified, onBrowse, expanded, controls }: {
  count: number; decision?: ReferenceImportDecision; unverified: boolean; onBrowse: () => void; expanded: boolean; controls: string;
}) {
  return (
    <section aria-label="参考版式原件" className="flex min-w-0 flex-wrap items-center justify-between gap-x-4 gap-y-2 border-t bg-muted/25 px-4 py-3">
      <div className="grid min-w-0 flex-1 basis-55 gap-1.5">
        <div className="flex flex-wrap items-center gap-2">
          <FileSpreadsheet aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
          <h3 className="text-sm font-semibold">参考版式原件</h3>
          <WorkbenchStatus>可选</WorkbenchStatus>
          <WorkbenchStatus tone={unverified ? "warning" : count > 0 ? "info" : "neutral"}>
            {unverified ? `上次读取 ${count} 份` : count > 0 ? `已识别 ${count} 份` : "未识别到参考版式文件"}
          </WorkbenchStatus>
        </div>
        <p className="text-xs text-muted-foreground">只用于匹配版式，不沿用参考工艺，也不是本项目生成的 SOP。</p>
        {decision && <p className="text-xs text-muted-foreground">上次导入 · {referenceDecisionLabels[decision]}</p>}
      </div>
      {count > 0 && <Button type="button" size="sm" variant="outline" aria-expanded={expanded} aria-controls={controls}
        onClick={onBrowse}>查看参考版式文件</Button>}
    </section>
  );
}

export function SourceInventory({ state, folder, locked, referenceDecision, beforeFiles }: {
  state: FolderState; folder: FolderView; locked: boolean; referenceDecision?: ReferenceImportDecision; beforeFiles: ReactNode;
}) {
  const inventoryId = useId();
  const searchInput = useRef<HTMLInputElement>(null);
  const disclosure = useRef<HTMLButtonElement>(null);
  const focusSearch = useRef(false);
  const files = state.files.filter((file) => !isOutput(state, file));
  const references = files.filter((file) => fileRole(file) === "finishedSop").length;
  const waiting = state.import.kind === "waiting" ? state.import : undefined;
  const [open, setOpen] = useState(Boolean(waiting?.duplicated.length || waiting?.ambiguous.length));
  const [scope, setScope] = useState<SourceGroup | null>(null);
  const [search, setSearch] = useState("");
  const [attentionOnly, setAttentionOnly] = useState(false);
  const [limit, setLimit] = useState(PAGE_SIZE);
  const attention = new Set(waiting?.ambiguous);
  for (const file of files) {
    const role = fileRole(file);
    if (file.source === "changed" || (role && waiting?.duplicated.includes(role))) attention.add(file.path);
  }
  const needle = search.trim().toLocaleLowerCase();
  const matches = files.filter((file) => {
    const roles = file.assigned ? [file.assigned] : file.recognized;
    const inScope = scope === REFERENCE ? fileRole(file) === "finishedSop"
      : !scope || roles.some((role) => scope.roles.some((candidate) => candidate === role));
    return inScope && (!attentionOnly || attention.has(file.path)) && (!needle || file.path.toLocaleLowerCase().includes(needle));
  });

  function focusFilter() {
    (searchInput.current ?? disclosure.current)?.focus();
  }

  useLayoutEffect(() => {
    if (!focusSearch.current) return;
    focusSearch.current = false;
    focusFilter();
  });

  function reveal(group: SourceGroup) {
    setScope(group);
    setOpen(true);
    setSearch("");
    setAttentionOnly(false);
    setLimit(PAGE_SIZE);
    if (open) focusFilter();
    else focusSearch.current = true;
  }

  function clearFilters() {
    setScope(null);
    setSearch("");
    setAttentionOnly(false);
    setLimit(PAGE_SIZE);
    focusFilter();
  }

  return (
    <>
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
                  aria-controls={inventoryId} aria-expanded={open && scope === group}
                  onClick={() => reveal(group)}>
                  <code>{entry.files[0].path}</code>{entry.files.length > 1 && ` 等 ${entry.files.length} 份`}
                </button> : <p className="text-xs text-muted-foreground">{roles.map((role) => roleLabels[role]).join(" / ")}</p>}
              </li>;
            })}
          </ul>
      <ReferenceScope count={references} decision={state.import.kind === "imported" ? referenceDecision : undefined}
        unverified={Boolean(folder.error)} onBrowse={() => reveal(REFERENCE)} expanded={open && scope === REFERENCE} controls={inventoryId} />
      {beforeFiles}
      <Collapsible open={open} onOpenChange={setOpen} className="group/files border-t">
        <CollapsibleTrigger asChild>
          <Button ref={disclosure} variant="ghost" className="w-full justify-start rounded-none px-4" aria-controls={inventoryId}>
            项目文件 <span className="text-xs text-muted-foreground">{files.length}</span>
            {attention.size > 0 && <WorkbenchStatus tone="warning">待核对 {attention.size}</WorkbenchStatus>}
            <ChevronDown className="ml-auto group-data-[state=open]/files:rotate-180" data-icon="inline-end" />
          </Button>
        </CollapsibleTrigger>
        <CollapsibleContent id={inventoryId}>
          {files.length > 0 && <div className="flex min-w-0 flex-wrap items-center gap-2 border-y bg-muted/35 px-4 py-2">
            <InputGroup className="basis-full @min-[34rem]/canvas:max-w-xs @min-[34rem]/canvas:basis-56">
              <InputGroupAddon><Search aria-hidden="true" /></InputGroupAddon>
              <InputGroupInput ref={searchInput} aria-label="按文件名或路径查找" placeholder="按文件名或路径查找" value={search}
                onChange={(event) => { setSearch(event.target.value); setLimit(PAGE_SIZE); }} />
            </InputGroup>
            {scope && <Button variant="secondary" size="sm" onClick={() => { setScope(null); setLimit(PAGE_SIZE); focusFilter(); }}
              aria-label={`清除类别筛选：${scope.label}`}>{scope.label} ×</Button>}
            {(attention.size > 0 || attentionOnly) && <Button variant={attentionOnly ? "secondary" : "outline"} size="sm"
              aria-pressed={attentionOnly} onClick={() => { setAttentionOnly(!attentionOnly); setLimit(PAGE_SIZE); }}>
              只看待核对
            </Button>}
            <span className="ml-auto text-xs text-muted-foreground">{matches.length} / {files.length} 个文件</span>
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
                    <TableCell><FileRoleMenu file={file} assign={folder.assign} disabled={locked} /></TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          ) : (
            <WorkbenchState kind="empty" title={files.length ? "没有匹配的文件" : "没有源文件"}
              actions={files.length > 0 && <Button size="sm" variant="outline" onClick={clearFilters}>清除文件筛选</Button>} />
          )}
          {matches.length > limit && <Button variant="ghost" size="sm" className="mx-4 mb-2" onClick={() => setLimit(limit + PAGE_SIZE)}>
            显示更多文件（{limit} / {matches.length}）
          </Button>}
        </CollapsibleContent>
      </Collapsible>
    </>
  );
}
