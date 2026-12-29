import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Box, Boxes, ChevronDown, ChevronRight, FileSpreadsheet, FolderOpen, Maximize, Minimize, Scan, Search, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { cn } from "@/lib/utils";
import { errorText } from "@/lib/api";
import { formatQuantity } from "@/lib/labels";
import type { ViewerAssembly } from "@/model/ViewerAssembly";
import type { ViewerMaterial } from "@/model/ViewerMaterial";
import { AssemblyScene } from "./AssemblyScene";
import { exact, occurrences, search, toggle, type Selection } from "./selection";
import "../globals.css";

const labels = { matched: "已匹配", confirmed: "已确认", needsReview: "待复核", notFound: "未找到" };
const fields = { drawingNo: "图号", revision: "版次", name: "名称", specification: "规格", count: "件数", contested: "其他候选行" };
const views = { iso: "等轴测", front: "正视", top: "俯视", fit: "适配所选" } as const;

function OpenFiles({ onOpen }: { onOpen: (assembly: ViewerAssembly, file: string) => void }) {
  const [step, setStep] = useState<File>();
  const [bom, setBom] = useState<File>();
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const pick = useRef<HTMLInputElement>(null);
  function accept(files: File[]) {
    const models = files.filter((f) => /\.ste?p$/i.test(f.name));
    const sheets = files.filter((f) => /\.xlsx?$/i.test(f.name));
    if (models.length > 1 || sheets.length > 1 || models.length + sheets.length !== files.length) {
      setError("请选择一份 STEP 和一份 XLS 或 XLSX 物料清单");
      return;
    }
    setError("");
    if (models[0]) setStep(models[0]);
    if (sheets[0]) setBom(sheets[0]);
  }
  async function open() {
    if (!step || !bom || pending) return;
    const data = new FormData();
    data.append("step", step);
    data.append("bom", bom);
    setError("");
    setPending(true);
    try {
      const response = await fetch("/api/open", { method: "POST", body: data });
      if (!response.ok) throw new Error(await response.text());
      onOpen(await response.json(), step.name);
    } catch (failure) {
      setError(errorText(failure));
      setPending(false);
    }
  }
  return <main className="grid h-full place-items-center bg-muted/40" onDragOver={(e) => e.preventDefault()}
    onDrop={(e) => { e.preventDefault(); if (!pending) accept([...e.dataTransfer.files]); }}>
    <section className="w-[480px] space-y-5">
      <h1 className="flex items-center gap-3 text-xl font-semibold"><Boxes className="size-7" />BOM 装配查看器</h1>
      <input type="file" hidden aria-label="选择文件" multiple ref={pick}
        onChange={(e) => { accept([...(e.target.files ?? [])]); e.target.value = ""; }} />
      <div className="divide-y overflow-hidden rounded-xl border bg-card shadow-xs">
        {(["step", "bom"] as const).map((slot) => {
          const model = slot === "step";
          const Icon = model ? Box : FileSpreadsheet;
          const file = model ? step : bom;
          return <button type="button" key={slot} disabled={pending} className="flex w-full items-center gap-4 px-5 py-5 text-left hover:bg-muted/60"
            onClick={() => { if (pick.current) { pick.current.accept = model ? ".stp,.step" : ".xls,.xlsx"; pick.current.click(); } }}>
            <Icon className="size-5 shrink-0 text-muted-foreground" />
            <span className="min-w-0 flex-1"><span className="block font-medium">{model ? "STEP 装配图" : "生产物料清单"}</span>
              <span className="mt-1 block truncate text-xs text-muted-foreground">{file?.name ?? (model ? ".stp / .step" : ".xls / .xlsx")}</span></span>
            <FolderOpen className="size-4 text-muted-foreground" />
          </button>;
        })}
      </div>
      {error && <p role="alert" className="max-h-40 overflow-auto break-all text-sm text-destructive">{error}</p>}
      <Button className="w-full" size="lg" disabled={!step || !bom || pending} onClick={open}>
        {pending ? <><Spinner />正在解析装配与物料…</> : "打开装配"}</Button>
    </section>
  </main>;
}

function Material({ row, selected, choose, only, disabled }: {
  row: ViewerMaterial; selected: readonly string[]; choose: (id?: string) => void; only: (id: string) => void; disabled: boolean;
}) {
  const [expanded, setExpanded] = useState(false);
  const ids = occurrences(row);
  const label = row.drawingNo || row.partNo;
  const unavailable = row.state === "notFound" || !ids.length;
  return <li className={cn("border-b px-3 py-3", selected.length > 0 && "bg-primary-soft")}>
    <div className="flex items-start gap-3">
      <Checkbox className="mt-1" aria-label={label} disabled={disabled || unavailable}
        checked={!selected.length ? false : selected.length === ids.length ? true : "indeterminate"} onCheckedChange={() => choose()} />
      <button type="button" className="min-w-0 flex-1 text-left" disabled={disabled || unavailable} onClick={() => choose()}>
        <span className="block break-all font-mono text-[13px] font-semibold">{label}</span>
        <span className="mt-0.5 block break-words text-[13px]">{row.name}</span>
        {row.drawingNo && <span className="mt-0.5 block break-all font-mono text-xs text-muted-foreground">{row.partNo}</span>}
        {row.specification && <span className="mt-1 block break-all text-xs text-muted-foreground">{row.specification}</span>}
      </button>
      <div className="flex shrink-0 flex-col items-end gap-1">
        <span className={cn("text-xs", row.state === "needsReview" ? "text-warning" : "text-muted-foreground")}>{labels[row.state]}</span>
        <span className="text-xs text-muted-foreground">用量 {formatQuantity(row.qtyProduct ?? undefined) || "—"}</span>
        {!unavailable && <Button size="xs" variant="ghost" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
          {selected.length ? selected.length + "/" : ""}{ids.length} 处{expanded ? <ChevronDown /> : <ChevronRight />}</Button>}
      </div>
    </div>
    {expanded && <div className="mt-2 ml-7 max-h-56 overflow-auto rounded-md border bg-background px-2">
      {row.candidates.map((group) => <div key={group.occurrences[0]} className="py-2">
        <p className="break-all text-xs text-muted-foreground">{group.component}</p>
        {group.occurrences.map((id) => <div key={id} className="flex items-center gap-2">
          <label className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 break-all py-1.5 font-mono text-xs">
            <Checkbox checked={selected.includes(id)} disabled={disabled} onCheckedChange={() => choose(id)} />{id}
          </label>
          <Button variant="ghost" size="xs" disabled={disabled} onClick={() => only(id)}>仅看此处</Button>
        </div>)}
      </div>)}
    </div>}
  </li>;
}

function Viewer({ assembly, name, close }: { assembly: ViewerAssembly; name: string; close: () => void }) {
  const [selection, setSelection] = useState<Selection>(new Map());
  const [query, setQuery] = useState("");
  const [selectedOnly, setSelectedOnly] = useState(false);
  const [full, setFull] = useState(false);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState("");
  const [orientation, setOrientation] = useState<{ preset: keyof typeof views; reset: number }>({ preset: "iso", reset: 0 });
  const selected = assembly.rows.filter((r) => selection.has(r.bomRow));
  const pending = selected.filter((r) => r.state === "needsReview");
  const rows = search(selectedOnly ? selected : assembly.rows, query);
  const paths = [...new Set([...selection.values()].flat())];
  function update(value: Selection) {
    setError("");
    setSelection(value);
    if (!value.size) setSelectedOnly(false);
  }
  useEffect(() => {
    const escape = (e: KeyboardEvent) => { if (e.key === "Escape") setFull(false); };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, []);

  return <main className="flex h-full min-h-0 flex-col">
    {!full && <header className="flex h-12 shrink-0 items-center gap-3 border-b px-4">
      <Boxes className="size-5" /><h1 className="font-semibold">BOM 装配查看器</h1>
      <span className="min-w-0 flex-1 truncate border-l pl-3 text-sm text-muted-foreground">{name}</span>
      <Button variant="outline" onClick={close}><FolderOpen />重新导入</Button>
    </header>}
    <div className="flex min-h-0 flex-1">
      {!full && <aside className="flex w-[350px] shrink-0 flex-col border-r">
        <div className="space-y-3 border-b px-3 py-3">
          <div className="flex items-center justify-between">
            <h2 className="font-semibold">生产物料清单 <span className="ml-1 text-xs font-normal tabular-nums text-muted-foreground">{assembly.rows.length}</span></h2>
            <Button variant="ghost" size="xs" disabled={!selection.size} onClick={() => update(new Map())}>恢复整机</Button>
          </div>
          <div className="relative">
            <Search className="pointer-events-none absolute left-2.5 top-2 size-4 text-muted-foreground" />
            <Input value={query} aria-label="搜索物料" placeholder="搜索图号、料号、名称或规格" className="px-8" autoFocus
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (!ready || e.nativeEvent.isComposing || e.key !== "Enter") return;
                const match = exact(rows, query);
                if (match && !selection.has(match.bomRow)) update(toggle(selection, match));
              }} />
            {query && <Button size="icon-xs" variant="ghost" aria-label="清空搜索" className="absolute top-1 right-1" onClick={() => setQuery("")}><X /></Button>}
          </div>
          <div className="flex items-center gap-1">
            <Button variant={selectedOnly ? "ghost" : "secondary"} size="xs" onClick={() => setSelectedOnly(false)}>全部</Button>
            <Button variant={selectedOnly ? "secondary" : "ghost"} size="xs" onClick={() => { setSelectedOnly(true); setQuery(""); }}>已选 {selection.size}</Button>
            <span className="ml-auto text-xs text-muted-foreground">{rows.length} 行</span>
          </div>
        </div>
        <ul className="min-h-0 flex-1 overflow-y-auto" key={query + selectedOnly}>
          {rows.map((r) => <Material key={r.bomRow} row={r} selected={selection.get(r.bomRow) ?? []} disabled={!ready}
            choose={(instance) => update(toggle(selection, r, instance))}
            only={(instance) => update(new Map([[r.bomRow, [instance]]]))} />)}
          {!rows.length && <li role="status" className="py-8 text-center text-sm text-muted-foreground">{selectedOnly && !selection.size ? "未选择物料" : "没有匹配的物料"}</li>}
        </ul>
      </aside>}
      <section className="flex min-w-0 flex-1 flex-col">
        {!full && <div className="flex h-11 shrink-0 items-center gap-1 border-b px-3">
          <span className="mr-auto text-xs tabular-nums">{paths.length ? `已选 ${selection.size} 种物料 · ${paths.length} 处` : "整机"}</span>
          {(Object.keys(views) as (keyof typeof views)[]).map((preset) => <Button key={preset} size="sm" variant="ghost"
            disabled={!ready} onClick={() => setOrientation({ preset, reset: orientation.reset + 1 })}>
            {preset === "fit" && <Scan />}{views[preset]}</Button>)}
          <Button variant="outline" size="sm" className="ml-2" disabled={!ready} onClick={() => setFull(true)}><Maximize />净屏</Button>
        </div>}
        <div className="group/stage relative min-h-0 flex-1 overflow-hidden bg-[#f4f5f7]">
          <AssemblyScene url={assembly.model} paths={paths} {...orientation} onReady={(count) => {
            if (count !== assembly.bodyCount) setError("显示模型实体数与装配清单不一致");
            else setReady(true);
          }} onError={setError} />
          {!ready && !error && <div role="status" className="absolute inset-0 flex items-center justify-center gap-2"><Spinner />载入三维模型…</div>}
          {error && <div role="alert" className="absolute inset-0 grid place-items-center bg-background px-10 text-destructive">{error}</div>}
          {pending.length > 0 && <div role="status" className="absolute top-3 left-3 max-h-[36%] max-w-[75%] overflow-auto rounded-md border border-warning/50 bg-warning-soft p-3 text-xs text-warning">
            {pending.map((row) => <p key={row.bomRow} className="break-words"><strong>待复核 · {row.drawingNo || row.partNo} {row.name} · {selection.get(row.bomRow)?.length} 处</strong>
              {"　"}{row.differences.map((d) => `${fields[d.field]} ${d.bom ?? "—"} / ${d.model ?? "—"}`).join("，") || row.candidates[0]?.reason}</p>)}
          </div>}
          {full && <div className="absolute top-0 right-0 p-3 opacity-0 hover:opacity-100 focus-within:opacity-100">
            <Button variant="outline" onClick={() => setFull(false)}><Minimize />退出净屏 Esc</Button>
          </div>}
        </div>
      </section>
    </div>
  </main>;
}

function App() {
  const [opened, setOpened] = useState<{ assembly: ViewerAssembly; name: string }>();
  return opened ? <Viewer {...opened} close={() => setOpened(undefined)} /> :
    <OpenFiles onOpen={(assembly, name) => setOpened({ assembly, name })} />;
}

createRoot(document.getElementById("root")!).render(<App />);
