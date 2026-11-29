import { Table } from "@raystack/apsara";
import { Box, Camera, Check, ChevronRight, ImageOff, LayoutGrid, List, Minus, PenLine, type LucideIcon } from "lucide-react";
import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Segmented } from "../components/Segmented";
import { CHANNEL_LABEL, NoJob, opCodeLabel, opName, StarMark } from "../components/opStatus";
import type { RenderChannel, StoredOperationState } from "../lib/api";
import { useWorkbenchStore } from "../store/workbench";

const CHANNELS = Object.keys(CHANNEL_LABEL) as RenderChannel[];

const CHANNEL_ICON: Record<RenderChannel, LucideIcon> = {
  cad_3d: Box,
  hybrid_port_diagram: PenLine,
  asset_photo_qa: Camera,
};

type Layout = "grid" | "list";

function ChannelChip({ channel }: { channel: RenderChannel }) {
  const Icon = CHANNEL_ICON[channel];
  return (
    <span className="chip chip-channel">
      <Icon size={13} strokeWidth={1.8} aria-hidden />
      {CHANNEL_LABEL[channel]}
    </span>
  );
}

function YesNo({ value, label }: { value: boolean; label: string }) {
  return value ? (
    <Check className="text-success" size={15} strokeWidth={2.2} aria-label={`${label}：是`} />
  ) : (
    <Minus className="text-muted" size={15} aria-label={`${label}：否`} />
  );
}

function OperationPreview({ op }: { op: StoredOperationState }) {
  const api = useWorkbenchStore((s) => s.api);
  const jobId = useWorkbenchStore((s) => s.jobId);
  const [src, setSrc] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    let objectUrl: string | null = null;
    setSrc(null);
    if (!api || !jobId) return;
    void api
      .fetchBlob(`/jobs/${encodeURIComponent(jobId)}/operations/${encodeURIComponent(op.slice.op_code)}/view`)
      .then((blob) => {
        if (cancelled) return;
        objectUrl = URL.createObjectURL(blob);
        setSrc(objectUrl);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [api, jobId, op.slice.op_code]);

  if (src) return <img className="asset-preview-img" src={src} alt={`${op.slice.op_code} 三维视图`} />;
  return (
    <span className="asset-preview-empty">
      <ImageOff size={30} strokeWidth={1.3} aria-hidden />
      <span>暂无预览</span>
    </span>
  );
}

function AssetMeta({ op }: { op: StoredOperationState }) {
  return (
    <div className="asset-meta">
      <span>标注 {op.candidate.callouts.length}</span>
      <span aria-hidden>·</span>
      <span>包围盒 {op.candidate.active_bboxes_px.length}</span>
      <span aria-hidden>·</span>
      <span className="asset-vlm">
        VLM <YesNo value={op.candidate.vlm_clarity_passed} label="VLM 清晰度" />
      </span>
    </div>
  );
}

function OpTitle({ op }: { op: StoredOperationState }) {
  return (
    <span className="cell-op">
      <span className="cell-op-code">{opCodeLabel(op.slice.op_code)}</span>
      {op.slice.is_critical_star ? <StarMark /> : null}
      <span className="cell-op-name">{opName(op.slice)}</span>
    </span>
  );
}

export function AssetsView() {
  const job = useWorkbenchStore((s) => s.job);
  const navigate = useNavigate();
  const [channel, setChannel] = useState<RenderChannel | "all">("all");
  const [layout, setLayout] = useState<Layout>("grid");

  if (!job) return <NoJob />;

  const counts = new Map<RenderChannel, number>();
  job.operations.forEach((op) => counts.set(op.slice.channel, (counts.get(op.slice.channel) ?? 0) + 1));
  const rows = channel === "all" ? job.operations : job.operations.filter((op) => op.slice.channel === channel);
  const open = (op: StoredOperationState) => navigate(`/studio/${encodeURIComponent(op.slice.op_code)}`);

  return (
    <div className="page">
      <header className="page-head page-head-inline">
        <h1 className="page-title">素材</h1>
        <p className="page-subtitle">每道工步的出图通道与排版产物</p>
      </header>
      <div className="assets-toolbar">
        <Segmented<RenderChannel | "all">
          label="按渲染通道筛选"
          variant="solid"
          value={channel}
          onChange={setChannel}
          options={[
            { value: "all", label: "全部", count: job.operations.length },
            ...CHANNELS.map((c) => ({ value: c, label: CHANNEL_LABEL[c], count: counts.get(c) ?? 0 })),
          ]}
        />
        <div className="view-toggle" role="group" aria-label="显示方式">
          <button type="button" aria-pressed={layout === "grid"} aria-label="网格" onClick={() => setLayout("grid")}>
            <LayoutGrid size={18} strokeWidth={1.6} />
          </button>
          <button type="button" aria-pressed={layout === "list"} aria-label="列表" onClick={() => setLayout("list")}>
            <List size={18} strokeWidth={1.6} />
          </button>
        </div>
      </div>

      {layout === "grid" ? (
        <ul className="asset-grid">
          {rows.map((op) => (
            <li key={op.slice.op_code}>
              <button type="button" className="card asset-card" onClick={() => open(op)}>
                <span className="asset-preview">
                  <OperationPreview op={op} />
                </span>
                <span className="asset-body">
                  <span className="asset-title">
                    <OpTitle op={op} />
                    <ChannelChip channel={op.slice.channel} />
                  </span>
                  <AssetMeta op={op} />
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <div className="card table-card">
          <Table>
            <Table.Header>
              <Table.Row>
                <Table.Head>工步</Table.Head>
                <Table.Head>渲染通道</Table.Head>
                <Table.Head className="col-num">标注</Table.Head>
                <Table.Head className="col-num">活动件包围盒</Table.Head>
                <Table.Head className="col-gate">剖切视图</Table.Head>
                <Table.Head className="col-gate">VLM 清晰度</Table.Head>
                <Table.Head className="col-action" aria-label="操作" />
              </Table.Row>
            </Table.Header>
            <Table.Body>
              {rows.map((op) => (
                <Table.Row key={op.slice.op_code}>
                  <Table.Cell>
                    <OpTitle op={op} />
                  </Table.Cell>
                  <Table.Cell>
                    <ChannelChip channel={op.slice.channel} />
                  </Table.Cell>
                  <Table.Cell className="col-num">{op.candidate.callouts.length}</Table.Cell>
                  <Table.Cell className="col-num">{op.candidate.active_bboxes_px.length}</Table.Cell>
                  <Table.Cell className="col-gate">
                    <YesNo value={op.candidate.has_section_cut} label="剖切视图" />
                  </Table.Cell>
                  <Table.Cell className="col-gate">
                    <YesNo value={op.candidate.vlm_clarity_passed} label="VLM 清晰度" />
                  </Table.Cell>
                  <Table.Cell className="col-action">
                    <button type="button" className="link-button" onClick={() => open(op)}>
                      打开工步 <ChevronRight size={14} aria-hidden />
                    </button>
                  </Table.Cell>
                </Table.Row>
              ))}
            </Table.Body>
          </Table>
        </div>
      )}
      {rows.length === 0 ? <p className="table-empty">该通道下没有工步</p> : null}
    </div>
  );
}
