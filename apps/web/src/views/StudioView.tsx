import { createUniver, LocaleType, type FUniver } from "@univerjs/presets";
import { UniverSheetsCorePreset } from "@univerjs/presets/preset-sheets-core";
import zhCN from "@univerjs/presets/preset-sheets-core/locales/zh-CN";
import "@univerjs/preset-sheets-core/lib/index.css";
import { useEffect, useMemo, useRef, useState } from "react";
import { Circle, Layer, Line, Rect, Stage, Text } from "react-konva";
import { useNavigate, useParams } from "react-router-dom";
import type { CalloutPlacementDto } from "../lib/api";
import { boxAttachPoint, clampRect, describeCallout, countLeaderCrossings } from "../lib/callout";
import { buildStepSheet, instructionRowsFor, readInstructions } from "../lib/sheet";
import { toUniverWorkbook, valuesToRows } from "../lib/univerSheet";
import { useWorkbenchStore } from "../store/workbench";

const CANVAS_W = 720;
const CANVAS_H = 560;
const INSTRUCTION_RANGE = "A4:A8";

function UniverSheet({ opCode }: { opCode: string }) {
  const operation = useWorkbenchStore((s) => s.operation(opCode));
  const updateInstructions = useWorkbenchStore((s) => s.updateInstructions);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const apiRef = useRef<FUniver | null>(null);
  // The server text as last written into the sheet; used to tell unsaved local edits
  // (which must not be clobbered) from a fresh server text worth syncing in.
  const appliedTextRef = useRef<string | null>(null);
  const [status, setStatus] = useState<string>("");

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
    const { univer, univerAPI } = createUniver({
      locale: LocaleType.ZH_CN,
      locales: { [LocaleType.ZH_CN]: zhCN },
      presets: [UniverSheetsCorePreset({ container: container.id })],
    });
    apiRef.current = univerAPI;
    const workbook = toUniverWorkbook(current, `${current.name} ${opCode}`);
    univerAPI.createWorkbook(workbook as never);
    appliedTextRef.current = serverText;
    return () => {
      apiRef.current = null;
      appliedTextRef.current = null;
      univer.dispose();
    };
    // `ready` mounts the workbook as soon as this opCode's sheet exists; later identity
    // changes of `sheet` are handled by the text-sync effect below, not a remount.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [opCode, ready]);

  // Sync a changed server text into the live workbook — unless the user has unsaved
  // edits in the instruction block, which win until they save.
  useEffect(() => {
    const api = apiRef.current;
    if (!api || serverText == null || serverText === appliedTextRef.current) return;
    const range = api.getActiveWorkbook()?.getActiveSheet()?.getRange(INSTRUCTION_RANGE);
    if (!range) return;
    const current = readInstructions(valuesToRows(range.getValues()));
    if (current !== appliedTextRef.current) return; // local unsaved edits present
    range.setValues(instructionRowsFor(serverText) as never);
    appliedTextRef.current = serverText;
  }, [serverText]);

  async function save() {
    const api = apiRef.current;
    if (!api) return;
    const values = api.getActiveWorkbook()?.getActiveSheet()?.getRange(INSTRUCTION_RANGE)?.getValues();
    if (!values) return;
    const text = readInstructions(valuesToRows(values));
    try {
      await updateInstructions(opCode, text);
      // The saved text is now both the sheet content and the server text, so the
      // sync effect must treat the range as clean again.
      appliedTextRef.current = text;
      setStatus("已保存工步说明");
    } catch {
      setStatus("");
      // the store surfaced the failure on its error channel
    }
  }

  if (!operation) {
    return <p className="app-hint">未找到工步 {opCode}。</p>;
  }

  return (
    <div className="studio-sheet">
      <div id={`univer_${opCode.replace(/[^A-Za-z0-9]/g, "_")}`} ref={containerRef} className="sheet-mount" />
      <div className="form-actions">
        <button type="button" onClick={() => void save()}>
          保存工步说明
        </button>
        {status ? <span className="app-hint">{status}</span> : null}
      </div>
    </div>
  );
}

function CalloutCanvas({ opCode }: { opCode: string }) {
  const operation = useWorkbenchStore((s) => s.operation(opCode));
  const updateCallouts = useWorkbenchStore((s) => s.updateCallouts);
  const [callouts, setCallouts] = useState<CalloutPlacementDto[]>([]);
  const [selected, setSelected] = useState<string | null>(null);

  useEffect(() => {
    setCallouts(operation ? operation.candidate.callouts.map((c) => ({ ...c })) : []);
  }, [operation]);

  if (!operation) return null;

  const crossings = countLeaderCrossings(callouts);
  const activeBoxes = operation.candidate.active_bboxes_px;
  const selectedCallout = callouts.find((c) => c.id === selected);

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

  return (
    <div className="studio-callouts">
      <Stage width={CANVAS_W} height={CANVAS_H}>
        <Layer>
          <Rect x={0} y={0} width={CANVAS_W} height={CANVAS_H} fill="#f8fafc" stroke="#cbd5e1" />
          {activeBoxes.map((box, i) => (
            <Rect
              key={`active_${i}`}
              x={box[0]}
              y={box[1]}
              width={box[2] - box[0]}
              height={box[3] - box[1]}
              stroke="#0ea5e9"
              dash={[6, 4]}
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
                  stroke={isSelected ? "#e11d48" : "#334155"}
                  strokeWidth={isSelected ? 2 : 1}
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
                stroke={isSelected ? "#e11d48" : "#1e293b"}
                strokeWidth={isSelected ? 2 : 1}
                fill="rgba(255,255,255,0.9)"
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
                x={box[0] + 6}
                y={box[1] + 6}
                text={c.label}
                fontSize={12}
                fill="#0f172a"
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
                radius={6}
                stroke="#e11d48"
                strokeWidth={2}
                listening={false}
              />
            ))}
        </Layer>
      </Stage>
      <div className="callout-readouts">
        <p>
          引线交叉 <strong className={crossings > 0 ? "app-error" : undefined}>{crossings}</strong> 处
        </p>
        {selectedCallout ? (
          <p>
            {selectedCallout.id} · adj1{" "}
            {describeCallout(selectedCallout).adj1} · adj2 {describeCallout(selectedCallout).adj2} ·{" "}
            x {describeCallout(selectedCallout).emu.x} EMU / y {describeCallout(selectedCallout).emu.y} EMU
          </p>
        ) : (
          <p className="app-hint">拖动标注框以调整位置，选中后显示 adj/EMU 读数。</p>
        )}
        <button
          type="button"
          disabled={crossings > 0}
          onClick={() => void updateCallouts(opCode, callouts)}
        >
          保存标注
        </button>
      </div>
    </div>
  );
}

export function StudioView() {
  const params = useParams();
  const navigate = useNavigate();
  const job = useWorkbenchStore((s) => s.job);
  const opCode = params.opCode ?? job?.operations[0]?.slice.op_code;

  const operations = useMemo(
    () => job?.operations.map((o) => o.slice) ?? [],
    [job],
  );

  if (!job) {
    return (
      <section>
        <h2>工步工作台</h2>
        <p className="app-hint">尚未载入作业，请先在「导入」页创建或载入。</p>
      </section>
    );
  }

  if (!opCode) {
    return (
      <section>
        <h2>工步工作台</h2>
        <p className="app-hint">该作业没有工步切片。</p>
      </section>
    );
  }

  const current = job.operations.find((o) => o.slice.op_code === opCode);

  return (
    <section>
      <h2>
        工步 {opCode}
        {current?.slice.is_critical_star ? " ★" : ""}
      </h2>
      <div className="op-tabs">
        {operations.map((slice) => (
          <button
            key={slice.op_code}
            type="button"
            className={slice.op_code === opCode ? "active" : undefined}
            onClick={() => navigate(`/studio/${encodeURIComponent(slice.op_code)}`)}
          >
            {slice.op_code}
          </button>
        ))}
      </div>
      <div className="studio-grid">
        <UniverSheet opCode={opCode} />
        <CalloutCanvas opCode={opCode} />
      </div>
      <p className="app-hint">
        3D 视口需先为 <code>apps/sop-viewport-web</code> 生成 wasm-bindgen glue，本页暂不挂载。
      </p>
    </section>
  );
}
