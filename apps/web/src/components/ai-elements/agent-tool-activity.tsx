"use client";

import {
  AlertCircle,
  Box,
  Check,
  ClipboardList,
  FileSearch,
  LoaderCircle,
  RefreshCw,
  Search,
  Wrench,
} from "lucide-react";
import { useEffect, useState } from "react";
import type { AgentRunPart, AgentRunPartGroup } from "../../lib/agentRun";
import { Button } from "../ui/shadcn/button";
import { Shimmer } from "./shimmer";
import { Tool, ToolContent, ToolHeader } from "./tool";

type ToolPart = Extract<AgentRunPart, { kind: "tool" }>;
type ToolGroup = Extract<AgentRunPartGroup, { kind: "tool_group" }>;

const iconByName: Record<string, typeof Wrench> = {
  job_overview: ClipboardList,
  list_operations: ClipboardList,
  get_operation: Wrench,
  search_bom: Search,
  inspect_bodies: Box,
  propose_revision: RefreshCw,
  propose_regenerate: RefreshCw,
};

function objectValue(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null ? value as Record<string, unknown> : null;
}

function unwrapItems(value: unknown): unknown {
  const record = objectValue(value);
  return record && "items" in record ? record.items : value;
}

function argumentSummary(part: ToolPart): string {
  const args = objectValue(part.args);
  if (!args) return "";
  const opCode = typeof args.op_code === "string" ? args.op_code : "";
  const partCode = typeof args.part_code === "string" ? args.part_code : "";
  const query = typeof args.query === "string" ? args.query : "";
  const reason = typeof args.reason === "string" ? args.reason : "";
  return [opCode, partCode, query ? `“${query}”` : "", reason ? `“${reason}”` : ""].filter(Boolean).join(" · ");
}

function sizeText(value: unknown): string {
  if (!Array.isArray(value) || value.some((number) => typeof number !== "number")) return "—";
  return value.map((number) => Number(number).toFixed(2)).join(" × ");
}

function BodyTable({ data }: { data: unknown }) {
  const unwrapped = unwrapItems(data);
  const result = objectValue(unwrapped);
  const bodies = Array.isArray(result?.bodies) ? result.bodies : Array.isArray(unwrapped) ? unwrapped : [];
  if (bodies.length === 0) return null;
  return (
    <table className="agent-run-body-table">
      <thead><tr><th>实体</th><th>尺寸 mm</th></tr></thead>
      <tbody>
        {bodies.map((body, index) => {
          const row = objectValue(body);
          return (
            <tr key={`${String(row?.name ?? "body")}-${index}`}>
              <td>{typeof row?.name === "string" ? row.name : `实体 ${index + 1}`}</td>
              <td>{sizeText(row?.size_mm)}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function OperationButtons({ part, onSelect }: { part: ToolPart; onSelect: (opCode: string) => void }) {
  if (part.name !== "get_operation" && part.name !== "list_operations") return null;
  const data = unwrapItems(part.data);
  const rows = Array.isArray(data) ? data : [data];
  return (
    <div className="agent-run-operation-links">
      {rows.map((item, index) => {
        const row = objectValue(item);
        const opCode = typeof row?.op_code === "string" ? row.op_code : "";
        if (!opCode) return null;
        return (
          <Button key={`${opCode}-${index}`} type="button" size="sm" variant="outline" onClick={() => onSelect(opCode)}>
            查看工位 {opCode}
          </Button>
        );
      })}
    </div>
  );
}

function ToolRow({ part, onSelect }: { part: ToolPart; onSelect: (opCode: string) => void }) {
  const Icon = iconByName[part.name] ?? FileSearch;
  const StateIcon = part.state === "running" ? LoaderCircle : part.state === "error" ? AlertCircle : Check;
  const summary = argumentSummary(part);
  return (
    <details className="agent-run-tool-row" open={part.state === "running"}>
      <summary>
        <Icon className="size-4 shrink-0" aria-hidden="true" />
        <strong>{part.label}</strong>
        <span className="agent-run-tool-args">{summary}</span>
        <span className="agent-run-tool-status">
          <StateIcon className={part.state === "running" ? "size-4 animate-spin" : "size-4"} aria-hidden="true" />
          {part.state === "running" ? "进行中" : part.state === "error" ? `失败 · ${part.ms ?? 0} ms` : `完成 · ${part.ms ?? 0} ms`}
        </span>
      </summary>
      <div className="agent-run-tool-details">
        {part.summary ? <p>{part.summary}</p> : null}
        <div className="agent-run-json-columns">
          <div><span>参数</span><pre><code>{JSON.stringify(part.args, null, 2)}</code></pre></div>
          <div><span>结果</span><pre><code>{JSON.stringify(part.data ?? null, null, 2)}</code></pre></div>
        </div>
        {part.name === "inspect_bodies" ? <BodyTable data={part.data} /> : null}
        <OperationButtons part={part} onSelect={onSelect} />
      </div>
    </details>
  );
}

function formatSeconds(ms: number): string {
  return `${(ms / 1000).toFixed(1)} 秒`;
}

export function AgentToolActivity({ group, onSelect }: { group: ToolGroup; onSelect: (opCode: string) => void }) {
  const runningPart = group.tools.find((tool) => tool.state === "running");
  const state = runningPart ? "running" : group.tools.some((tool) => tool.state === "error") ? "failed" : "done";
  const duration = group.tools.reduce((total, tool) => total + (tool.ms ?? 0), 0);
  const [open, setOpen] = useState(Boolean(runningPart));
  const headerProps = {
    title: runningPart
      ? <Shimmer>{`正在执行 ${runningPart.label}…`}</Shimmer>
      : `已执行 ${group.tools.length} 步 · ${formatSeconds(duration)}`,
  };

  useEffect(() => {
    setOpen(Boolean(runningPart));
  }, [Boolean(runningPart)]);

  return (
    <Tool state={state} open={open} onOpenChange={setOpen} className="agent-run-tool-group">
      <ToolHeader {...headerProps} state={state} />
      <ToolContent className="agent-run-tool-group-content">
        {group.tools.map((part) => <ToolRow key={part.id} part={part} onSelect={onSelect} />)}
      </ToolContent>
    </Tool>
  );
}
