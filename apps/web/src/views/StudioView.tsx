import { Button, IconButton, Spinner, toastManager } from "@raystack/apsara";
import { createUniver, defaultTheme, LocaleType, type FUniver } from "@univerjs/presets";
import { UniverSheetsCorePreset } from "@univerjs/presets/preset-sheets-core";
import zhCN from "@univerjs/presets/preset-sheets-core/locales/zh-CN";
import "@univerjs/preset-sheets-core/lib/index.css";
import {
  Box,
  Check,
  ChevronLeft,
  ChevronRight,
  Eye,
  EyeOff,
  Maximize,
  MousePointer2,
  PencilLine,
  SendHorizontal,
  Sparkles,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Circle, Image as KonvaImage, Layer, Line, Rect, Stage, Text } from "react-konva";
import { useNavigate, useParams } from "react-router-dom";
import { CHANNEL_LABEL, isGenerating, NoJob, opCodeLabel, opName, StarMark, StatusDot, StatusText } from "../components/opStatus";
import type { CalloutPlacementDto, ChatMessage, GuardrailScorecard, OperationAuthor, StoredOperationState } from "../lib/api";
import { boxAttachPoint, clampRect, countLeaderCrossings, describeCallout } from "../lib/callout";
import { translateReason } from "../lib/messages";
import { buildStepSheet, instructionRowsFor, readInstructions } from "../lib/sheet";
import { toUniverWorkbook, valuesToRows } from "../lib/univerSheet";
import { useWorkbenchStore } from "../store/workbench";

const CANVAS_W = 720;
const CANVAS_H = 560;
/** readInstructions takes sheet rows from the top, so read from A1; the block itself is A4:A8. */
const INSTRUCTION_READ_RANGE = "A1:A8";
const INSTRUCTION_WRITE_RANGE = "A4:A8";

const INK = "#1d1d1f";
const ACCENT = "#1d5c8f";
const ANCHOR = "#d93025";
const FRAME = "#e5e5e2";

const ZOOM_MIN = 0.4;
const ZOOM_MAX = 2;
const ZOOM_STEP = 0.1;

function UniverSheet({ opCode }: { opCode: string }) {
  const operation = useWorkbenchStore((s) => s.operation(opCode));
  const updateInstructions = useWorkbenchStore((s) => s.updateInstructions);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const apiRef = useRef<FUniver | null>(null);
  // The server text as last written into the sheet; used to tell unsaved local edits
  // (which must not be clobbered) from a fresh server text worth syncing in.
  const appliedTextRef = useRef<string | null>(null);
  const [saving, setSaving] = useState(false);

  const sheet = useMemo(
    () => (operation ? buildStepSheet(operation.slice, operation.candidate.instructions_text) : null),
    [operation],
  );
  const sheetRef = useRef(sheet);
  sheetRef.current = sheet;
  const serverText = operation?.candidate.instructions_text ?? null;
  const ready = sheet !== null;

  // Mount once per opCode: rebuilding on every job reload would drop unsaved edits,
  // cursor and scroll position.
  useEffect(() => {
    const container = containerRef.current;
    const current = sheetRef.current;
    if (!container || !current) return;
    // Univer keeps per-container DOM state and disposes asynchronously; under StrictMode the
    // second mount would share the first instance's container and render blank. Give each
    // mount its own host element and tear the old instance down after the new one exists.
    const host = document.createElement("div");
    host.className = "sheet-host";
    container.appendChild(host);
    const { univer, univerAPI } = createUniver({
      locale: LocaleType.ZH_CN,
      locales: { [LocaleType.ZH_CN]: zhCN },
      theme: defaultTheme,
      presets: [UniverSheetsCorePreset({ container: host })],
    });
    apiRef.current = univerAPI;
    const workbook = toUniverWorkbook(current, `${current.name} ${opCode}`);
    univerAPI.createWorkbook(workbook as never);
    appliedTextRef.current = serverText;
    return () => {
      apiRef.current = null;
      appliedTextRef.current = null;
      setTimeout(() => {
        univer.dispose();
        host.remove();
      }, 0);
    };
    // `ready` mounts the workbook as soon as this opCode's sheet exists; later identity
    // changes of `sheet` are handled by the text-sync effect below, not a remount.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [opCode, ready]);

  function readSheetText(api: FUniver): string | null {
    const values = api.getActiveWorkbook()?.getActiveSheet()?.getRange(INSTRUCTION_READ_RANGE)?.getValues();
    return values ? readInstructions(valuesToRows(values)) : null;
  }

  // Sync a changed server text into the live workbook — unless the user has unsaved
  // edits in the instruction block, which win until they save.
  useEffect(() => {
    const api = apiRef.current;
    if (!api || serverText == null || serverText === appliedTextRef.current) return;
    const range = api.getActiveWorkbook()?.getActiveSheet()?.getRange(INSTRUCTION_WRITE_RANGE);
    if (!range) return;
    if (readSheetText(api) !== appliedTextRef.current) return; // local unsaved edits present
    range.setValues(instructionRowsFor(serverText) as never);
    appliedTextRef.current = serverText;
  }, [serverText]);

  async function save() {
    const api = apiRef.current;
    if (!api) return;
    const text = readSheetText(api);
    if (text == null) return;
    setSaving(true);
    try {
      await updateInstructions(opCode, text);
      // The saved text is now both the sheet content and the server text, so the
      // sync effect must treat the range as clean again.
      appliedTextRef.current = text;
      toastManager.add({ title: "工步说明已保存并重新校验", type: "success" });
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="card studio-card">
      <header className="card-head">
        <h2 className="card-title">工步表</h2>
      </header>
      <div ref={containerRef} className="sheet-mount" />
      <footer className="card-foot">
        <span className="hint">双击单元格编辑，工步说明位于 A4:A8 合并区。</span>
        <Button variant="outline" color="neutral" leadingIcon={<PencilLine size={16} />} loading={saving} onClick={() => void save()}>
          保存工步说明
        </Button>
      </footer>
    </section>
  );
}

/// 本工序的 3D 视图（零件高亮、前序半透明）；没有对应实体的工序由服务端回退为整机图。
function useOperationView(opCode: string): HTMLImageElement | null {
  const api = useWorkbenchStore((s) => s.api);
  const jobId = useWorkbenchStore((s) => s.job?.job_id);
  const hasBackdrop = useWorkbenchStore((s) => s.job?.has_backdrop ?? false);
  const [image, setImage] = useState<HTMLImageElement | null>(null);

  useEffect(() => {
    setImage(null);
    if (!api || !jobId || !hasBackdrop) return;
    let url: string | null = null;
    let cancelled = false;
    api
      .fetchBlob(`/jobs/${encodeURIComponent(jobId)}/operations/${encodeURIComponent(opCode)}/view`)
      .then((blob) => {
        if (cancelled) return;
        url = URL.createObjectURL(blob);
        const img = new window.Image();
        img.onload = () => {
          if (!cancelled) setImage(img);
        };
        img.src = url;
      })
      .catch((e: unknown) => {
        if (!cancelled) {
          toastManager.add({ title: "底图加载失败", description: e instanceof Error ? e.message : String(e), type: "error" });
        }
      });
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [api, jobId, hasBackdrop, opCode]);

  return image;
}

function CalloutCanvas({ opCode }: { opCode: string }) {
  const operation = useWorkbenchStore((s) => s.operation(opCode));
  const updateCallouts = useWorkbenchStore((s) => s.updateCallouts);
  const backdrop = useOperationView(opCode);
  const [callouts, setCallouts] = useState<CalloutPlacementDto[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [zoom, setZoom] = useState(1);
  const frameRef = useRef<HTMLDivElement | null>(null);
  // 生成进度轮询每次都会换掉 operation 对象；只有服务端标注真的变了才覆盖本地拖动。
  const serverCallouts = JSON.stringify(operation?.candidate.callouts ?? []);

  useEffect(() => {
    setCallouts(JSON.parse(serverCallouts) as CalloutPlacementDto[]);
  }, [serverCallouts]);

  function fitZoom() {
    const width = frameRef.current?.clientWidth;
    if (!width) return;
    setZoom(Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, (width - 2) / CANVAS_W)));
  }

  useLayoutEffect(fitZoom, []);

  if (!operation) return null;

  const crossings = countLeaderCrossings(callouts);
  const activeBoxes = operation.candidate.active_bboxes_px;
  const selectedCallout = callouts.find((c) => c.id === selected);
  const readout = selectedCallout ? describeCallout(selectedCallout) : null;
  const changeZoom = (delta: number) =>
    setZoom((z) => Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round((z + delta) * 10) / 10)));

  function move(id: string, dx: number, dy: number) {
    setCallouts((prev) =>
      prev.map((c) =>
        c.id === id
          ? {
              ...c,
              box_rect_px: [
                c.box_rect_px[0] + dx,
                c.box_rect_px[1] + dy,
                c.box_rect_px[2] + dx,
                c.box_rect_px[3] + dy,
              ],
            }
          : c,
      ),
    );
  }

  function toggleVisible(id: string) {
    setCallouts((prev) => prev.map((c) => (c.id === id ? { ...c, visible: !c.visible } : c)));
  }

  async function save() {
    setSaving(true);
    try {
      await updateCallouts(opCode, callouts);
      if (!useWorkbenchStore.getState().error) toastManager.add({ title: "标注已保存并重新校验", type: "success" });
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setSaving(false);
    }
  }

  return (
    <section className="card studio-card">
      <header className="card-head">
        <h2 className="card-title">标注排版</h2>
        <div className="card-actions">
          <span className={`pill ${crossings > 0 ? "pill-danger" : "pill-success"}`}>
            <span className="pill-dot" aria-hidden />
            引线交叉 {crossings} 处
          </span>
          <Button disabled={crossings > 0} loading={saving} onClick={() => void save()}>
            保存标注
          </Button>
        </div>
      </header>
      <div className="toolbar" role="toolbar" aria-label="标注工具">
        <div className="toolbar-group">
          <IconButton size={3} aria-label="选择并拖动标注" aria-pressed data-active>
            <MousePointer2 size={17} />
          </IconButton>
          <IconButton
            size={3}
            aria-label={selectedCallout?.visible === false ? "显示选中标注" : "隐藏选中标注"}
            disabled={!selectedCallout}
            onClick={() => selectedCallout && toggleVisible(selectedCallout.id)}
          >
            {selectedCallout?.visible === false ? <Eye size={17} /> : <EyeOff size={17} />}
          </IconButton>
        </div>
        <span className="toolbar-divider" aria-hidden />
        <div className="toolbar-group">
          <IconButton size={3} aria-label="缩小" disabled={zoom <= ZOOM_MIN} onClick={() => changeZoom(-ZOOM_STEP)}>
            <ZoomOut size={17} />
          </IconButton>
          <span className="toolbar-zoom">{Math.round(zoom * 100)}%</span>
          <IconButton size={3} aria-label="放大" disabled={zoom >= ZOOM_MAX} onClick={() => changeZoom(ZOOM_STEP)}>
            <ZoomIn size={17} />
          </IconButton>
          <IconButton size={3} aria-label="适配宽度" onClick={fitZoom}>
            <Maximize size={17} />
          </IconButton>
        </div>
      </div>
      <div ref={frameRef} className="canvas-frame">
        <Stage width={CANVAS_W * zoom} height={CANVAS_H * zoom} scaleX={zoom} scaleY={zoom}>
          <Layer>
            <Rect
              x={0}
              y={0}
              width={CANVAS_W}
              height={CANVAS_H}
              fill="#ffffff"
              stroke={FRAME}
              onMouseDown={() => setSelected(null)}
            />
            {backdrop ? (
              <KonvaImage image={backdrop} x={0} y={0} width={CANVAS_W} height={CANVAS_H} listening={false} />
            ) : null}
            {activeBoxes.map((box, i) => (
              <Rect
                key={`active_${i}`}
                x={box[0]}
                y={box[1]}
                width={box[2] - box[0]}
                height={box[3] - box[1]}
                stroke={ACCENT}
                strokeWidth={1.25}
                dash={[6, 4]}
                listening={false}
              />
            ))}
            {callouts
              .filter((c) => c.visible)
              .map((c) => {
                const box = clampRect(c.box_rect_px);
                const attach = boxAttachPoint(c.anchor_px, box);
                const isSelected = selected === c.id;
                return (
                  <Line
                    key={`leader_${c.id}`}
                    points={[c.anchor_px[0], c.anchor_px[1], attach[0], attach[1]]}
                    stroke={isSelected ? ACCENT : INK}
                    strokeWidth={isSelected ? 2 : 1}
                    listening={false}
                  />
                );
              })}
            {callouts.map((c) => {
              const isSelected = selected === c.id;
              const box = clampRect(c.box_rect_px);
              return (
                <Rect
                  key={`box_${c.id}`}
                  x={box[0]}
                  y={box[1]}
                  width={box[2] - box[0]}
                  height={box[3] - box[1]}
                  stroke={isSelected ? ACCENT : INK}
                  strokeWidth={isSelected ? 2 : 1}
                  cornerRadius={4}
                  fill="#ffffff"
                  opacity={c.visible ? 1 : 0.35}
                  draggable
                  onMouseDown={() => setSelected(c.id)}
                  onDragEnd={(e) => move(c.id, e.target.x() - box[0], e.target.y() - box[1])}
                />
              );
            })}
            {callouts.map((c) => {
              const box = clampRect(c.box_rect_px);
              return (
                <Text
                  key={`label_${c.id}`}
                  x={box[0] + 8}
                  y={box[1] + 6}
                  text={c.label}
                  fontSize={13}
                  fontFamily="-apple-system, 'SF Pro Text', 'PingFang SC', 'Microsoft YaHei', sans-serif"
                  fill={INK}
                  opacity={c.visible ? 1 : 0.35}
                  listening={false}
                />
              );
            })}
            {callouts
              .filter((c) => c.visible)
              .map((c) => (
                <Circle
                  key={`anchor_${c.id}`}
                  x={c.anchor_px[0]}
                  y={c.anchor_px[1]}
                  radius={4.5}
                  fill="#ffffff"
                  stroke={ANCHOR}
                  strokeWidth={1.5}
                  listening={false}
                />
              ))}
          </Layer>
        </Stage>
      </div>
      <footer className="callout-readout">
        {selectedCallout && readout ? (
          <>
            <span className="mono">{selectedCallout.id}</span>
            {selectedCallout.visible || operation.candidate.has_section_cut ? null : (
              <span className="readout-warn">已隐藏 · 无剖切视图，G3 将不通过</span>
            )}
            <span>adj1 {readout.adj1}</span>
            <span>adj2 {readout.adj2}</span>
            <span>x {readout.emu.x} EMU</span>
            <span>y {readout.emu.y} EMU</span>
          </>
        ) : (
          <span className="hint">拖动标注框调整位置；选中后显示 adj 与 EMU 读数。虚线框为本工步新装零件。</span>
        )}
      </footer>
    </section>
  );
}

const AUTHOR_LABEL: Record<OperationAuthor, string> = {
  template: "导入模板",
  agent: "智能体生成",
  engineer: "工程师修改",
};

function generationNote(op: StoredOperationState): string | null {
  const gen = op.generation;
  if (!gen) return null;
  switch (gen.state) {
    case "queued":
      return "排队等待智能体生成";
    case "running":
      return "智能体正在编写作业内容";
    case "done":
      return gen.attempts && gen.attempts > 1 ? `智能体已生成（重试 ${gen.attempts - 1} 次后通过校验）` : "智能体已生成";
    case "skipped":
      return "生成期间已手动修改，保留工程师版本";
    case "failed":
      if (gen.error?.startsWith("GUARDRAIL_REJECTED")) return "智能体生成未通过 G1/G2 校验，已保留模板";
      if (gen.error === "INTERRUPTED") return "生成被服务重启中断，可重新生成";
      if (gen.error?.startsWith("AGENT_BAD_REPLY")) return "智能体回复格式异常，可重新生成";
      if (gen.error?.startsWith("CONTEXT_BUDGET_EXCEEDED")) return "本工序内容超出单工序上下文预算，无法自动生成";
      return "智能体调用失败，请检查 Pi 的模型与认证配置后重新生成";
  }
}

function GatePills({ scorecard }: { scorecard: GuardrailScorecard }) {
  const reasons = Object.values(scorecard.gates).flatMap((g) => g.reasons);
  return (
    <>
      <div className="chat-gates">
        {(Object.entries(scorecard.gates) as Array<[string, { passed: boolean }]>).map(([gate, verdict]) => (
          <span key={gate} className={`pill pill-sm ${verdict.passed ? "pill-success" : "pill-danger"}`}>
            {gate}
          </span>
        ))}
      </div>
      {reasons.length > 0 ? (
        <ul className="chat-reasons">
          {reasons.map((r) => (
            <li key={r}>{translateReason(r)}</li>
          ))}
        </ul>
      ) : null}
    </>
  );
}

function ChatBubble({ message, opCode, currentText }: { message: ChatMessage; opCode: string; currentText: string }) {
  const updateInstructions = useWorkbenchStore((s) => s.updateInstructions);
  const [applying, setApplying] = useState(false);
  const applied = message.proposal === currentText;

  async function apply(text: string) {
    setApplying(true);
    try {
      await updateInstructions(opCode, text);
      toastManager.add({ title: "修改稿已写入工步并重新校验", type: "success" });
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setApplying(false);
    }
  }

  return (
    <li className={`chat-msg chat-msg-${message.role}`}>
      <p className="chat-text">{message.text}</p>
      {message.proposal !== undefined ? (
        <div className="chat-proposal">
          <span className="chat-proposal-label">修改稿</span>
          <pre className="chat-proposal-text">{message.proposal}</pre>
          {message.proposal_scorecard ? <GatePills scorecard={message.proposal_scorecard} /> : null}
          <Button
            size="small"
            variant={applied ? "outline" : "solid"}
            color={applied ? "neutral" : "accent"}
            leadingIcon={applied ? <Check size={14} /> : undefined}
            disabled={applied}
            loading={applying}
            onClick={() => message.proposal !== undefined && void apply(message.proposal)}
          >
            {applied ? "已是当前内容" : "应用到工步"}
          </Button>
        </div>
      ) : null}
    </li>
  );
}

function ChatPanel({ opCode }: { opCode: string }) {
  const operation = useWorkbenchStore((s) => s.operation(opCode));
  const sendChat = useWorkbenchStore((s) => s.sendChat);
  const [draft, setDraft] = useState("");
  const [pending, setPending] = useState<string | null>(null);
  const logRef = useRef<HTMLOListElement | null>(null);
  const messageCount = operation?.chat.length ?? 0;

  useEffect(() => {
    const log = logRef.current;
    if (log) log.scrollTop = log.scrollHeight;
  }, [messageCount, pending]);

  if (!operation) return null;

  const note = generationNote(operation);
  const generating = isGenerating(operation);

  async function send() {
    const message = draft.trim();
    if (!message || pending) return;
    setPending(message);
    setDraft("");
    try {
      await sendChat(opCode, message);
    } catch {
      setDraft(message);
    } finally {
      setPending(null);
    }
  }

  return (
    <aside className="card chat-panel" aria-label="工步助手">
      <header className="card-head card-head-rule chat-head">
        <h2 className="card-title">工步助手</h2>
        <span className="chip chip-channel">{AUTHOR_LABEL[operation.author]}</span>
      </header>
      {note ? (
        <p className={`chat-note${generating ? " is-busy" : ""}`} role="status">
          {generating ? <Spinner size={1} /> : null}
          {note}
        </p>
      ) : null}
      <ol ref={logRef} className="chat-log">
        {messageCount === 0 && !pending ? (
          <li className="chat-empty hint">
            针对本工步提问或提出修改，例如“补一条焊点目检”。助手只看本工步的物料、工装和工艺路线；给出修改稿时会先过 G1–G4 校验，由你决定是否写入。
          </li>
        ) : null}
        {operation.chat.map((m) => (
          <ChatBubble key={`${m.at}_${m.role}`} message={m} opCode={opCode} currentText={operation.candidate.instructions_text} />
        ))}
        {pending ? (
          <>
            <li className="chat-msg chat-msg-user">
              <p className="chat-text">{pending}</p>
            </li>
            <li className="chat-msg chat-msg-assistant chat-thinking">
              <Spinner size={1} />
              正在思考…
            </li>
          </>
        ) : null}
      </ol>
      <form
        className="chat-input"
        onSubmit={(e) => {
          e.preventDefault();
          void send();
        }}
      >
        <textarea
          className="chat-textarea"
          rows={3}
          placeholder="输入消息，Enter 发送，Shift+Enter 换行"
          value={draft}
          disabled={pending !== null}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              void send();
            }
          }}
        />
        <IconButton type="submit" size={3} aria-label="发送" disabled={!draft.trim() || pending !== null}>
          <SendHorizontal size={17} />
        </IconButton>
      </form>
    </aside>
  );
}

export function StudioView() {
  const params = useParams();
  const navigate = useNavigate();
  const job = useWorkbenchStore((s) => s.job);
  const generate = useWorkbenchStore((s) => s.generate);
  const [queueing, setQueueing] = useState(false);

  if (!job) return <NoJob />;

  const operations = job.operations;
  const opCode = params.opCode ?? operations[0]?.slice.op_code;
  if (!opCode) {
    return (
      <div className="page">
        <p className="hint">该作业没有工步切片。</p>
      </div>
    );
  }

  const index = operations.findIndex((o) => o.slice.op_code === opCode);
  const current = operations[index];
  const go = (code: string) => navigate(`/studio/${encodeURIComponent(code)}`);
  const prev = operations[index - 1]?.slice.op_code;
  const next = operations[index + 1]?.slice.op_code;
  const generatable = operations.filter((o) => o.author === "template" && !o.signoff && !isGenerating(o)).length;

  async function queueGeneration() {
    setQueueing(true);
    try {
      const queued = await generate();
      toastManager.add({ title: `已排队 ${queued} 道工步，由智能体逐道编写`, type: "success" });
    } catch {
      // the store surfaced the failure on its error channel
    } finally {
      setQueueing(false);
    }
  }

  return (
    <div className="page studio">
      <nav className="card op-rail" aria-label="工步导航">
        <h2 className="card-title op-rail-title">工步导航</h2>
        <ol className="op-rail-list">
          {operations.map((op) => {
            const code = op.slice.op_code;
            return (
              <li key={code}>
                <button
                  type="button"
                  className="op-rail-item"
                  aria-current={code === opCode ? "step" : undefined}
                  onClick={() => go(code)}
                >
                  <StatusDot op={op} />
                  <span className="op-rail-text">
                    <span className="op-rail-code">
                      {opCodeLabel(code)}
                      {op.slice.is_critical_star ? <StarMark /> : null}
                    </span>
                    <span className="op-rail-name">{opName(op.slice)}</span>
                  </span>
                </button>
              </li>
            );
          })}
        </ol>
      </nav>

      <div className="studio-main">
        <header className="studio-head">
          <div className="studio-title">
            <h1 className="page-title">
              {opCode ? opCodeLabel(opCode) : null} {current ? opName(current.slice) : "未找到该工步"}
            </h1>
            {current ? (
              <div className="studio-tags">
                {current.slice.is_critical_star ? (
                  <span className="chip chip-star">
                    <StarMark />
                    关键工位
                  </span>
                ) : null}
                <span className="chip">
                  <Box size={15} strokeWidth={1.6} aria-hidden />
                  {CHANNEL_LABEL[current.slice.channel] ?? current.slice.channel}
                </span>
                <span className="chip">
                  <StatusText op={current} />
                </span>
              </div>
            ) : null}
          </div>
          <div className="studio-nav">
            <Button
              variant="outline"
              color="neutral"
              leadingIcon={<Sparkles size={16} />}
              disabled={generatable === 0}
              loading={queueing}
              onClick={() => void queueGeneration()}
            >
              用智能体生成（{generatable}）
            </Button>
            <Button variant="outline" color="neutral" leadingIcon={<ChevronLeft size={16} />} disabled={!prev} onClick={() => prev && go(prev)}>
              上一步
            </Button>
            <Button variant="outline" color="neutral" trailingIcon={<ChevronRight size={16} />} disabled={!next} onClick={() => next && go(next)}>
              下一步
            </Button>
          </div>
        </header>

        {current ? (
          <div className="studio-panels">
            <UniverSheet key={`sheet_${opCode}`} opCode={opCode} />
            <CalloutCanvas key={`callouts_${opCode}`} opCode={opCode} />
          </div>
        ) : (
          <p className="hint">当前作业里没有工步 {opCode}，请从左侧工步导航选择。</p>
        )}
      </div>

      {current ? <ChatPanel key={`chat_${opCode}`} opCode={opCode} /> : null}
    </div>
  );
}
