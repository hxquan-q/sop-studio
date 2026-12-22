import { Box, ChevronDown, File, FileSpreadsheet, ListOrdered, Search, Table2 } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { cn } from "@/lib/utils";
import { WorkbenchState, WorkbenchStatus } from "@/components/workbench";
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel,
  DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { fileRole, isOutput, requiredSources, roleLabels, sourceStatus, type SourceStatus } from "@/lib/folder";
import type { FileRole } from "../model/FileRole";
import type { FolderFile } from "../model/FolderFile";
import type { FolderState } from "../model/FolderState";
import type { ReferenceImportDecision } from "../model/ReferenceImportDecision";
import type { FolderView } from "../shell/useFolder";
import type { ReviewSourceFiles } from "./SourceImportFeedback";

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

function FileRoleMenu({ file, disabled, assign, restoreListFocus }: {
  file: FolderFile;
  disabled: boolean;
  assign: (path: string, role: FileRole | null, origin: HTMLButtonElement | null) => void;
  restoreListFocus: () => void;
}) {
  const description = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const role = fileRole(file);
  const ambiguous = !file.assigned && file.recognized.length > 1;
  const label = ambiguous ? "待指认" : role ? roleLabels[role] : "未识别";
  const origin = file.assigned ? "（手动指认）" : role ? "（内容识别）" : "";

  useLayoutEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);

  return (
    <>
      <span id={description} className="sr-only">当前用途：{label}{origin}</span>
      <DropdownMenu open={open && !disabled} onOpenChange={(next) => { if (!next || !disabled) setOpen(next); }}>
        <DropdownMenuTrigger asChild>
          <Button ref={trigger} size="sm" variant="outline" aria-disabled={disabled || undefined} className="aria-disabled:opacity-50"
            aria-label={`指定 ${file.path} 的用途`} aria-describedby={description}>
            {label}<ChevronDown data-icon="inline-end" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-40" onCloseAutoFocus={(event) => {
          if (!trigger.current?.isConnected && document.activeElement === document.body) {
            event.preventDefault();
            restoreListFocus();
          }
        }}>
          <DropdownMenuLabel>用作</DropdownMenuLabel>
          <DropdownMenuRadioGroup value={role ?? ""} aria-label="文件用途">
            {ASSIGNABLE.map((candidate) => (
              <DropdownMenuRadioItem key={candidate} value={candidate}
                onSelect={() => { if (!disabled) assign(file.path, candidate, trigger.current); }}>
                {roleLabels[candidate]}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
          {file.assigned && <>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuItem onSelect={() => { if (!disabled) assign(file.path, null, trigger.current); }}>
                清除手动指认
              </DropdownMenuItem>
            </DropdownMenuGroup>
          </>}
        </DropdownMenuContent>
      </DropdownMenu>
    </>
  );
}


const PAGE_SIZE = 12;
const REFERENCE = { label: "参考版式", roles: ["finishedSop"] } as const;
type SourceGroup = (typeof requiredSources)[number] | typeof REFERENCE;

const referenceDecisionLabels: Record<ReferenceImportDecision, string> = {
  layoutOnly: "仅用于匹配版式",
  notUsed: "未使用参考",
  omittedByEngineer: "工程师已排除参考",
  routeDirectory: "工艺路线取自参考目录",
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
        <p className="text-xs text-muted-foreground">{decision === "routeDirectory"
          ? "工艺路线的工序号、名称和顺序取自它的目录；参数、步骤和署名不沿用，它也不是本项目生成的 SOP。"
          : "只用于匹配版式，不沿用参考工艺，也不是本项目生成的 SOP。"}</p>
        {decision && <p className="text-xs text-muted-foreground">上次导入 · {referenceDecisionLabels[decision]}</p>}
      </div>
      {count > 0 && <Button type="button" size="sm" variant="outline" aria-expanded={expanded} aria-controls={controls}
        onClick={onBrowse}>查看参考版式文件</Button>}
    </section>
  );
}

export function SourceInventory({ state, folder, locked, referenceDecision, feedback, queue }: {
  state: FolderState; folder: FolderView; locked: boolean; referenceDecision?: ReferenceImportDecision;
  feedback: (review: ReviewSourceFiles) => ReactNode; queue: (review: ReviewSourceFiles) => ReactNode;
}) {
  const inventoryId = useId();
  const searchInput = useRef<HTMLInputElement>(null);
  const disclosure = useRef<HTMLButtonElement>(null);
  const focusSearch = useRef(false);
  const lastRoleTrigger = useRef<HTMLButtonElement | null>(null);
  const files = state.files.filter((file) => !isOutput(state, file));
  const references = files.filter((file) => fileRole(file) === "finishedSop").length;
  const waiting = state.import.kind === "waiting" ? state.import : undefined;
  const [open, setOpen] = useState(Boolean(waiting?.duplicated.length || waiting?.ambiguous.length));
  const [scope, setScope] = useState<SourceGroup | null>(null);
  const [search, setSearch] = useState("");
  const [attentionOnly, setAttentionOnly] = useState(false);
  const [limit, setLimit] = useState(PAGE_SIZE);
  const [focusRevealedPath, setFocusRevealedPath] = useState<string>();
  const revealedRow = useRef<HTMLTableRowElement>(null);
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

  useLayoutEffect(() => {
    if (!lastRoleTrigger.current || lastRoleTrigger.current.isConnected) return;
    lastRoleTrigger.current = null;
    // 保存后文件可能不再符合当前类别。只修复焦点落到页面主体，不抢走主动移走的焦点。
    if (document.activeElement === document.body) focusFilter();
  });

  useLayoutEffect(() => {
    if (focusRevealedPath === undefined) return;
    if (revealedRow.current) revealedRow.current.focus();
    else focusFilter();
    setFocusRevealedPath(undefined);
  }, [focusRevealedPath]);

  function reveal(group: SourceGroup) {
    setScope(group);
    setOpen(true);
    setSearch("");
    setAttentionOnly(false);
    setLimit(PAGE_SIZE);
    if (open) focusFilter();
    else focusSearch.current = true;
  }

  function reviewFiles(onlyAttention: boolean) {
    setScope(null);
    setOpen(true);
    setSearch("");
    setAttentionOnly(onlyAttention);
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

  const requiredEntries = requiredSources.map((group) => ({
    group,
    entry: sourceStatus(state, group.roles),
  }));
  const readinessBarColor = (status: SourceStatus) => {
    if (folder.error) return "bg-muted";
    if (status === "current") return "bg-success";
    if (status === "recognized") return "bg-primary/60";
    if (status === "changed" || status === "duplicated" || status === "missing") return "bg-warning/70";
    return "bg-muted";
  };

  return (
    <>
      {feedback(reviewFiles)}
      <div aria-hidden="true" className="grid grid-cols-3 gap-1 border-t bg-muted/20 px-4 py-1.5">
        {requiredEntries.map(({ group, entry }) => (
          <span key={group.label} className={cn("h-1 rounded-full transition-colors", readinessBarColor(entry.status))} />
        ))}
      </div>
      <ul aria-label="所需原件" className="grid min-w-0 gap-px border-t bg-border @min-[46rem]/canvas:grid-cols-3">
        {requiredEntries.map(({ group, entry }, index) => {
          const { label, roles } = group;
          const [text, tone] = SOURCE_STATUS[entry.status];
          const Icon = SOURCE_ICONS[index] ?? File;
          const activeScope = open && scope === group;
          return <li key={label} className={cn(
            "flex min-w-0 flex-col gap-1.5 border-l-2 px-4 py-2.5 transition-colors",
            activeScope
              ? "border-l-primary bg-primary-soft/35"
              : folder.error ? "border-l-transparent [background-color:color-mix(in_srgb,var(--muted)_25%,var(--card))]"
              : entry.status === "current" ? "border-l-success [background-color:color-mix(in_srgb,var(--muted)_25%,var(--card))]"
              : entry.status === "recognized" ? "border-l-primary/50 [background-color:color-mix(in_srgb,var(--muted)_25%,var(--card))]"
              : entry.status === "unlisted" ? "border-l-transparent [background-color:color-mix(in_srgb,var(--muted)_25%,var(--card))]"
              : "border-l-warning/70 [background-color:color-mix(in_srgb,var(--muted)_25%,var(--card))]",
          )}>
            <div className="flex flex-wrap items-center gap-2">
              <Icon aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
              <span className="mr-auto text-sm font-semibold">{label}</span><WorkbenchStatus tone={folder.error ? "neutral" : tone}>{folder.error ? `上次：${text}` : text}</WorkbenchStatus>
            </div>
            {entry.files[0] ? <button type="button"
              className="truncate rounded-sm text-left text-xs text-primary underline-offset-2 hover:underline focus-visible:ring-2 focus-visible:ring-ring"
              aria-label={`查看原件：${label}`} title={entry.files.map((file) => file.path).join("、")}
              aria-controls={inventoryId} aria-expanded={activeScope}
              onClick={() => reveal(group)}>
              <code>{entry.files[0].path}</code>{entry.files.length > 1 && ` 等 ${entry.files.length} 份`}
            </button> : <p className="text-xs text-muted-foreground">{roles.map((role) => roleLabels[role]).join(" / ")}</p>}
          </li>;
        })}
      </ul>
      <ReferenceScope count={references} decision={state.import.kind === "imported" ? referenceDecision : undefined}
        unverified={Boolean(folder.error)} onBrowse={() => reveal(REFERENCE)} expanded={open && scope === REFERENCE} controls={inventoryId} />
      {queue(reviewFiles)}
      <Collapsible open={open} onOpenChange={setOpen} className="group/files border-t">
        <CollapsibleTrigger asChild>
          <Button ref={disclosure} variant="ghost" className="w-full justify-start gap-2 rounded-none px-4" aria-controls={inventoryId}>
            <span>项目文件</span>
            <span className="inline-flex min-w-5 items-center justify-center rounded-full bg-muted px-1.5 text-[11px] leading-4 text-muted-foreground tabular-nums">{files.length}</span>
            {attention.size > 0 && <WorkbenchStatus tone="warning">待核对 {attention.size}</WorkbenchStatus>}
            <ChevronDown className="ml-auto transition-transform duration-150 group-data-[state=open]/files:rotate-180" data-icon="inline-end" />
          </Button>
        </CollapsibleTrigger>
        <CollapsibleContent id={inventoryId}>
          {files.length > 0 && <div className="flex min-w-0 flex-wrap items-center gap-2 border-y bg-muted/35 px-4 py-2">
            <InputGroup className="basis-full @min-[34rem]/canvas:max-w-xs @min-[34rem]/canvas:basis-56">
              <InputGroupAddon><Search aria-hidden="true" /></InputGroupAddon>
              <InputGroupInput ref={searchInput} aria-label="按文件名或路径查找" placeholder="按文件名或路径查找" value={search}
                onChange={(event) => { setSearch(event.target.value); setLimit(PAGE_SIZE); }} />
            </InputGroup>
            <div role="group" aria-label="按原件类别筛选" className="flex min-w-0 flex-wrap items-center gap-1">
              {requiredSources.map((group) => {
                const active = scope === group;
                return (
                  <Button key={group.label} type="button" size="xs" variant="outline"
                    aria-pressed={active}
                    className="rounded-full aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary"
                    onClick={() => { setScope(active ? null : group); setLimit(PAGE_SIZE); }}>
                    {group.label}
                  </Button>
                );
              })}
              {references > 0 && (
                <Button type="button" size="xs" variant="outline"
                  aria-pressed={scope === REFERENCE}
                  className="rounded-full aria-pressed:border-primary aria-pressed:bg-primary-soft aria-pressed:text-primary"
                  onClick={() => { setScope(scope === REFERENCE ? null : REFERENCE); setLimit(PAGE_SIZE); }}>
                  {REFERENCE.label}
                </Button>
              )}
            </div>
            {scope && <Button variant="secondary" size="sm" onClick={() => { setScope(null); setLimit(PAGE_SIZE); focusFilter(); }}
              aria-label={`清除类别筛选：${scope.label}`}>{scope.label} ×</Button>}
            {(attention.size > 0 || attentionOnly) && <Button variant={attentionOnly ? "secondary" : "outline"} size="sm"
              aria-pressed={attentionOnly} onClick={() => { setAttentionOnly(!attentionOnly); setLimit(PAGE_SIZE); }}>
              只看待核对
            </Button>}
            <span role="status" aria-atomic="true" className="ml-auto text-xs text-muted-foreground tabular-nums">
              <span aria-hidden="true">{matches.length} / {files.length} 个文件</span>
              <span className="sr-only">匹配 {matches.length} 个文件，共 {files.length} 个。已显示 {Math.min(matches.length, limit)} 个。</span>
            </span>
          </div>}
          {matches.length ? (
            <Table aria-label="项目文件">
              <TableHeader><TableRow>
                <TableHead scope="col">文件</TableHead><TableHead scope="col" className="w-28">用途</TableHead>
              </TableRow></TableHeader>
              <TableBody>
                {matches.slice(0, limit).map((file) => (
                  <TableRow key={file.path} tabIndex={-1}
                    ref={file.path === focusRevealedPath ? revealedRow : undefined}
                    className="focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring">
                    <TableCell className="w-full max-w-0 whitespace-normal">
                      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                        <File aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
                        <code className="min-w-0 flex-1 wrap-anywhere text-xs">{file.path}</code>
                        {file.source === "changed" && <WorkbenchStatus tone="warning">已改动</WorkbenchStatus>}
                        {waiting?.ambiguous.includes(file.path) && <WorkbenchStatus tone="warning">用途不明确</WorkbenchStatus>}
                        {waiting?.duplicated.some((role) => fileRole(file) === role) && <WorkbenchStatus tone="warning">用途重复</WorkbenchStatus>}
                      </div>
                    </TableCell>
                    <TableCell><FileRoleMenu file={file} disabled={locked} restoreListFocus={focusFilter}
                      assign={(path, role, origin) => {
                        lastRoleTrigger.current = origin;
                        folder.assign(path, role);
                      }} /></TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          ) : (
            <WorkbenchState kind="empty" title={files.length ? "没有匹配的文件" : "没有源文件"}
              actions={files.length > 0 && <Button size="sm" variant="outline" onClick={clearFilters}>清除文件筛选</Button>} />
          )}
          {matches.length > limit && <Button variant="ghost" size="sm" className="mx-4 mb-2"
            onClick={(event) => {
              if (document.activeElement === event.currentTarget) setFocusRevealedPath(matches[limit]?.path);
              setLimit(limit + PAGE_SIZE);
            }}>
            显示更多文件（{limit} / {matches.length}）
          </Button>}
        </CollapsibleContent>
      </Collapsible>
    </>
  );
}
