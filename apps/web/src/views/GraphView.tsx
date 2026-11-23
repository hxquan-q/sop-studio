import { Checkbox, EmptyState, IconButton, Input } from "@raystack/apsara";
import {
  Background,
  BackgroundVariant,
  Handle,
  MiniMap,
  Panel,
  Position,
  ReactFlow,
  useReactFlow,
  useViewport,
  type Node,
  type NodeMouseHandler,
  type NodeProps,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import { ChevronRight, Maximize, Minus, MousePointerClick, Plus, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { NoJob, opCodeLabel, opName, StarMark, StatusDot } from "../components/opStatus";
import { buildProductFlow, type PartFlowNode, type PartLane } from "../lib/graph";
import { useWorkbenchStore } from "../store/workbench";

const MAX_OP_CHIPS = 3;

function PartNode({ data, selected }: NodeProps<Node<PartFlowNode>>) {
  const extra = data.op_codes.length - MAX_OP_CHIPS;
  return (
    <div className="part-node" data-selected={selected || undefined}>
      <Handle type="target" position={Position.Left} />
      <div className="part-node-head">
        <span className="part-node-name" title={data.bom_name}>
          {data.bom_name.split("\\")[0]}
        </span>
        <span className="part-node-qty">
          ×{data.bom_qty} {data.unit}
        </span>
      </div>
      <div className="part-node-code mono">{data.part_code}</div>
      <div className="part-node-ops">
        {data.op_codes.slice(0, MAX_OP_CHIPS).map((code) => (
          <span key={code} className="chip chip-mono">
            {code}
          </span>
        ))}
        {extra > 0 ? <span className="chip">+{extra}</span> : null}
      </div>
      <Handle type="source" position={Position.Right} />
    </div>
  );
}

function LaneNode({ data }: NodeProps<Node<PartLane>>) {
  const op = useWorkbenchStore((s) => s.operation(data.op_code));
  return (
    <div className="lane-node">
      <div className="lane-head">
        <div className="lane-title">
          {op ? <StatusDot op={op} /> : null}
          <span className="mono">{opCodeLabel(data.op_code)}</span>
          {data.is_critical_star ? <StarMark /> : null}
          <span className="lane-name">{opName(data)}</span>
        </div>
        <div className="lane-meta">
          共 {data.part_count} 个零件 · {data.op_count} 道工步
        </div>
      </div>
    </div>
  );
}

const NODE_TYPES = { part: PartNode, lane: LaneNode };

function ZoomBar() {
  const { zoomIn, zoomOut, fitView } = useReactFlow();
  const { zoom } = useViewport();
  return (
    <Panel position="bottom-left" className="zoom-panel">
      <div className="toolbar">
        <div className="toolbar-group">
          <IconButton size={2} aria-label="缩小" onClick={() => void zoomOut()}>
            <Minus size={16} />
          </IconButton>
          <span className="toolbar-zoom">{Math.round(zoom * 100)}%</span>
          <IconButton size={2} aria-label="放大" onClick={() => void zoomIn()}>
            <Plus size={16} />
          </IconButton>
        </div>
        <div className="toolbar-group">
          <IconButton size={2} aria-label="适配画布" onClick={() => void fitView({ padding: 0.1 })}>
            <Maximize size={16} />
          </IconButton>
        </div>
      </div>
    </Panel>
  );
}

function PartDetail({ part }: { part: PartFlowNode | null }) {
  const job = useWorkbenchStore((s) => s.job);
  const navigate = useNavigate();
  if (!part) {
    return (
      <EmptyState
        icon={<MousePointerClick size={24} />}
        heading="选择一个零件"
        subHeading="点选画布中的零件节点，查看数量与使用工步。"
      />
    );
  }
  const sheetName = (code: string) => {
    const slice = job?.operations.find((o) => o.slice.op_code === code)?.slice;
    return slice ? opName(slice) : "";
  };
  return (
    <>
      <h2 className="detail-title">
        {part.bom_name} <span className="mono">{part.part_code}</span>
      </h2>
      <dl className="detail-list">
        <div>
          <dt>数量</dt>
          <dd>
            {part.bom_qty} {part.unit}
          </dd>
        </div>
        <div>
          <dt>实例数</dt>
          <dd>{part.occurrence_count}</dd>
        </div>
      </dl>
      <h3 className="section-title">使用工步</h3>
      <ul className="usage-list">
        {part.op_codes.map((code) => (
          <li key={code}>
            <span className="chip chip-mono">{code}</span>
            <span className="usage-name">{sheetName(code)}</span>
            <button
              type="button"
              className="link-button"
              onClick={() => navigate(`/studio/${encodeURIComponent(code)}`)}
            >
              打开 <ChevronRight size={14} aria-hidden />
            </button>
          </li>
        ))}
      </ul>
    </>
  );
}

export function GraphView() {
  const job = useWorkbenchStore((s) => s.job);
  const [query, setQuery] = useState("");
  const [hiddenLanes, setHiddenLanes] = useState<ReadonlySet<string>>(new Set());
  const [selectedId, setSelectedId] = useState<string | null>(null);

  const slices = useMemo(() => job?.operations.map((o) => o.slice) ?? [], [job]);
  const flow = useMemo(() => buildProductFlow(slices, { hiddenLanes, query }), [slices, hiddenLanes, query]);
  const nodes = useMemo(
    () => flow.nodes.map((n) => (n.id === selectedId ? { ...n, selected: true } : n)),
    [flow.nodes, selectedId],
  );
  const selectedPart = useMemo(() => {
    const node = flow.nodes.find((n) => n.id === selectedId && n.type === "part");
    return node ? (node.data as PartFlowNode) : null;
  }, [flow.nodes, selectedId]);

  if (!job) return <NoJob />;

  function toggleLane(opCode: string, visible: boolean) {
    setHiddenLanes((prev) => {
      const next = new Set(prev);
      if (visible) next.delete(opCode);
      else next.add(opCode);
      return next;
    });
  }

  const onNodeClick: NodeMouseHandler = (_, node) => {
    if (node.type === "part") setSelectedId(node.id);
  };

  return (
    <div className="page page-fill">
      <header className="page-head">
        <h1 className="page-title">产品图谱 · {job.product_code}</h1>
        <p className="page-subtitle">
          {flow.partCount} 个零件 · {job.operations.length} 道工步 · 按首次出现的工步分组
        </p>
      </header>
      <div className="graph-layout">
        <aside className="card graph-filter">
          <Input
            leadingIcon={<Search size={16} />}
            placeholder="搜索零件名称或编码"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            aria-label="搜索零件"
          />
          <h3 className="section-title">工步分组</h3>
          <ul className="lane-filter-list">
            {flow.lanes.map((lane) => (
              <li key={lane.op_code}>
                <label className="lane-filter">
                  <Checkbox
                    checked={!hiddenLanes.has(lane.op_code)}
                    onCheckedChange={(checked) => toggleLane(lane.op_code, checked === true)}
                  />
                  <span className="lane-filter-text">
                    <span className="lane-filter-code">
                      <span className="mono">{opCodeLabel(lane.op_code)}</span>
                      {lane.is_critical_star ? <StarMark /> : null}
                    </span>
                    <span className="lane-filter-name">{opName(lane)}</span>
                  </span>
                  <span className="lane-filter-count">{lane.part_count}</span>
                </label>
              </li>
            ))}
          </ul>
          <h3 className="section-title">图例</h3>
          <ul className="legend">
            <li>
              <span className="legend-swatch legend-part" aria-hidden />
              <span>
                零件节点<small>名称、编码、数量</small>
              </span>
            </li>
            <li>
              <span className="legend-swatch legend-selected" aria-hidden />
              <span>
                当前选中<small>选中的零件节点</small>
              </span>
            </li>
            <li>
              <span className="legend-swatch legend-lane" aria-hidden />
              <span>
                工步泳道<small>按首次出现的工步分组</small>
              </span>
            </li>
            <li>
              <span className="legend-star" aria-hidden>
                <StarMark />
              </span>
              <span>
                关键工位<small>需双人会签的工步</small>
              </span>
            </li>
          </ul>
        </aside>
        <div className="card graph-canvas">
          {flow.nodes.length === 0 ? (
            <EmptyState icon={<Search size={24} />} heading="没有匹配的零件" subHeading="调整搜索词或勾选更多工步分组。" />
          ) : (
            <ReactFlow
              nodes={nodes}
              edges={flow.edges}
              nodeTypes={NODE_TYPES}
              defaultViewport={{ x: 24, y: 24, zoom: 1 }}
              onNodeClick={onNodeClick}
              onPaneClick={() => setSelectedId(null)}
              nodesDraggable={false}
              nodesConnectable={false}
              minZoom={0.2}
            >
              <Background variant={BackgroundVariant.Dots} gap={20} size={1.2} color="#d6d6d2" />
              <ZoomBar />
              <MiniMap
                pannable
                zoomable
                nodeColor={(n) => (n.type === "lane" ? "#eef3f8" : n.id === selectedId ? "#1d5c8f" : "#d9dde2")}
                maskColor="rgba(245,245,243,0.7)"
              />
            </ReactFlow>
          )}
        </div>
        <aside className="card graph-detail">
          <PartDetail part={selectedPart} />
        </aside>
      </div>
    </div>
  );
}
