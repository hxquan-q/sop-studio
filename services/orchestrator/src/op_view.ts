import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { countSegmentCrossings, formatBomQty, type CalloutPlacementDto, type OperationSliceDto } from "./guardrails";

const execFileAsync = promisify(execFile);

export type Vec3 = [number, number, number];
type Rect = [number, number, number, number];

export interface EvalBody {
  name: string;
  bbox?: { min: Vec3; max: Vec3 } | null;
}

export interface HighlightPart {
  part_code: string;
  bom_name: string;
  occurrences: string[];
  anchors_mm?: Vec3[];
}

/// solidcraft 正交轨道相机：Z 朝上，可见半高 = 0.4 × distance。
export interface OrbitCamera {
  target: Vec3;
  yaw: number;
  pitch: number;
  distance: number;
}

export interface OperationView {
  camera: OrbitCamera;
  highlight: string[];
  /// 前序工序已装上的实体，淡灰半透明衬托；其余尚未装配的实体隐藏。
  context: string[];
  callouts: CalloutPlacementDto[];
  active_bboxes_px: Rect[];
}

/// 与 solidcraft 标准 iso 视角（右前上方）一致，和整机图朝向相同。
const ISO_YAW = -Math.PI / 4;
const ISO_PITCH = Math.atan(1 / Math.SQRT2);
const MAX_CALLOUTS = 6;
const BOX_W = 152;
const BOX_H = 36;
const BOX_PITCH = 70;
const BOX_LEFT = 24;
const MODEL_LEFT = 200;
const MARGIN = 24;
const MAX_CALLOUT_LABEL_CODEPOINTS = 8;
/// 放大到零件时至少保留整机适配视野的这一比例，看得出零件装在哪里。
const MIN_CONTEXT = 0.35;
/// 每张图一个 solidcraft 进程，约 10–16 s、占一个 CPU 核。
const RENDER_CONCURRENCY = 3;
let activeRenders = 0;
const waitingRenders: Array<() => void> = [];

const acquireRenderSlot = () =>
  activeRenders < RENDER_CONCURRENCY
    ? (activeRenders++, Promise.resolve())
    : new Promise<void>((resolve) => waitingRenders.push(resolve));

const releaseRenderSlot = () => {
  const next = waitingRenders.shift();
  if (next) next();
  else activeRenders--;
};

const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const add = (a: Vec3, b: Vec3, k = 1): Vec3 => [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];

function basis(yaw: number, pitch: number) {
  const forward: Vec3 = [Math.sin(yaw) * Math.cos(pitch), Math.cos(yaw) * Math.cos(pitch), -Math.sin(pitch)];
  const right: Vec3 = [Math.cos(yaw), -Math.sin(yaw), 0];
  const up: Vec3 = [
    right[1] * forward[2] - right[2] * forward[1],
    right[2] * forward[0] - right[0] * forward[2],
    right[0] * forward[1] - right[1] * forward[0],
  ];
  return { forward, right, up };
}

function corners(box: { min: Vec3; max: Vec3 }): Vec3[] {
  const out: Vec3[] = [];
  for (const x of [box.min[0], box.max[0]]) {
    for (const y of [box.min[1], box.max[1]]) {
      for (const z of [box.min[2], box.max[2]]) {
        out.push([x, y, z]);
      }
    }
  }
  return out;
}

function screenExtent(points: Vec3[], right: Vec3, up: Vec3) {
  const rs = points.map((p) => dot(p, right));
  const us = points.map((p) => dot(p, up));
  return { rMin: Math.min(...rs), rMax: Math.max(...rs), uMin: Math.min(...us), uMax: Math.max(...us) };
}

function center(box: { min: Vec3; max: Vec3 }): Vec3 {
  return [(box.min[0] + box.max[0]) / 2, (box.min[1] + box.max[1]) / 2, (box.min[2] + box.max[2]) / 2];
}

function permutations(n: number): number[][] {
  if (n <= 1) return [[...Array(n).keys()]];
  return permutations(n - 1).flatMap((perm) =>
    Array.from({ length: n }, (_, i) => [...perm.slice(0, i), n - 1, ...perm.slice(i)]),
  );
}

function calloutLabel(bomName: string, suffix = ""): string {
  const name = Array.from(bomName.trim());
  const suffixLength = Array.from(suffix).length;
  const maxNameLength = Math.max(0, MAX_CALLOUT_LABEL_CODEPOINTS - suffixLength);
  if (name.length <= maxNameLength) return `${name.join("")}${suffix}`;
  if (maxNameLength === 0) return suffix;
  return `${maxNameLength === 1 ? "" : name.slice(0, maxNameLength - 1).join("")}…${suffix}`;
}

/// 等轴测视角对准本工序零件，标注圈落在零件包围盒中心的投影上，标注框排在左栏、引线互不交叉。
/// 没有对应实体（测试、包装、虚拟耗材）时 highlight 为空，调用方沿用整机图，不标注。
export function planOperationView(
  bodies: EvalBody[],
  slice: Pick<OperationSliceDto, "active_parts" | "historical_occurrences">,
  [width, height]: [number, number],
  highlightParts?: HighlightPart[],
): OperationView {
  const plannedParts = slice.active_parts.length > 0
    ? slice.active_parts.map((part) => ({
        occurrences: part.occurrences,
        label: calloutLabel(part.bom_name, `×${formatBomQty(part.station_qty ?? part.bom_qty)}`),
      }))
    : (highlightParts ?? []).map((part) => ({
        occurrences: part.occurrences,
        label: calloutLabel(part.bom_name),
      }));
  const boxes = new Map<string, { min: Vec3; max: Vec3 }>();
  for (const body of bodies) {
    if (body.bbox) boxes.set(body.name, body.bbox);
  }
  const { forward, right, up } = basis(ISO_YAW, ISO_PITCH);
  const partBodies = plannedParts.map((part) => [...new Set(part.occurrences.filter((name) => boxes.has(name)))]);
  const highlight = [...new Set(partBodies.flat())];
  const lit = new Set(highlight);
  const context = [...new Set(slice.historical_occurrences.filter((name) => boxes.has(name) && !lit.has(name)))];

  const whole = screenExtent([...boxes.values()].flatMap(corners), right, up);
  const focusPoints = highlight.length ? highlight.flatMap((name) => corners(boxes.get(name)!)) : [...boxes.values()].flatMap(corners);
  const focus = screenExtent(focusPoints, right, up);
  const region: Rect = highlight.length
    ? [MODEL_LEFT, MARGIN, width - MARGIN, height - MARGIN]
    : [MARGIN, MARGIN, width - MARGIN, height - MARGIN];
  const regionW = region[2] - region[0];
  const regionH = region[3] - region[1];
  const fit = (e: typeof whole) => Math.min(regionW / Math.max(e.rMax - e.rMin, 1e-6), regionH / Math.max(e.uMax - e.uMin, 1e-6));
  const scale = Math.min(fit(focus), fit(whole) / MIN_CONTEXT);

  const focusCenter3d = focusPoints.reduce((acc, p) => add(acc, p, 1 / focusPoints.length), [0, 0, 0] as Vec3);
  const targetR = (focus.rMin + focus.rMax) / 2 - ((region[0] + region[2]) / 2 - width / 2) / scale;
  const targetU = (focus.uMin + focus.uMax) / 2 - (height / 2 - (region[1] + region[3]) / 2) / scale;
  const target = add(add(add([0, 0, 0], forward, dot(focusCenter3d, forward)), right, targetR), up, targetU);
  const project = (p: Vec3): [number, number] => [
    width / 2 + (dot(p, right) - targetR) * scale,
    height / 2 - (dot(p, up) - targetU) * scale,
  ];
  const camera: OrbitCamera = { target, yaw: ISO_YAW, pitch: ISO_PITCH, distance: height / (0.8 * scale) };

  // 多个物料可能对应同一实体；同一点引出两条引线会被 G4 判为交叉，只标第一项。
  const anchors: Array<{ label: string; anchor: [number, number] }> = [];
  const calloutLimit = slice.active_parts.length === 0 && highlightParts?.length ? 8 : MAX_CALLOUTS;
  plannedParts.forEach((part, idx) => {
    const first = partBodies[idx]![0];
    if (!first || anchors.length >= calloutLimit) return;
    const [x, y] = project(center(boxes.get(first)!));
    if (anchors.some((a) => Math.hypot(a.anchor[0] - x, a.anchor[1] - y) < 6)) return;
    anchors.push({ label: part.label, anchor: [Math.round(x), Math.round(y)] });
  });
  anchors.sort((a, b) => a.anchor[1] - b.anchor[1]);
  const top = Math.round((height - (anchors.length - 1) * BOX_PITCH - BOX_H) / 2);
  const slots: Rect[] = anchors.map((_, i) => [BOX_LEFT, top + i * BOX_PITCH, BOX_LEFT + BOX_W, top + i * BOX_PITCH + BOX_H]);
  const build = (order: number[]): CalloutPlacementDto[] =>
    anchors.map(({ label, anchor }, i) => ({
      id: `callout_${i + 1}`,
      label,
      anchor_px: anchor,
      box_rect_px: slots[order[i]!]!,
      visible: true,
    }));
  let callouts = build(anchors.map((_, i) => i));
  if (countSegmentCrossings(callouts) > 0) {
    callouts = permutations(anchors.length)
      .map(build)
      .reduce((best, next) => (countSegmentCrossings(next) < countSegmentCrossings(best) ? next : best));
  }

  const active_bboxes_px: Rect[] = [];
  if (highlight.length) {
    const [x0, y0] = project(add(add([0, 0, 0], right, focus.rMin), up, focus.uMax));
    const [x1, y1] = project(add(add([0, 0, 0], right, focus.rMax), up, focus.uMin));
    active_bboxes_px.push([Math.floor(x0), Math.floor(y0), Math.ceil(x1), Math.ceil(y1)]);
  }
  return { camera, highlight, context, callouts, active_bboxes_px };
}

/// 本工序零件实色高亮，前序已装零件淡灰半透明，未装零件隐藏。
export async function renderOperationView(
  solidcraftBin: string,
  stpPath: string,
  bodyNames: string[],
  view: OperationView,
  [width, height]: [number, number],
  outPng: string,
): Promise<void> {
  const shown = new Set([...view.highlight, ...view.context]);
  const hidden = bodyNames.filter((name) => !shown.has(name));
  const scriptPath = `${outPng}.script.json`;
  fs.writeFileSync(
    scriptPath,
    JSON.stringify({
      commands: [
        // solidcraft 对空 items 直接报错。
        ...(hidden.length ? [{ command: "browser.visibility", params: { items: hidden, visible: false } }] : []),
        ...(view.context.length
          ? [{ command: "appearance.assign", params: { bodies: view.context, color: "#b8c0ca", opacity: 0.3 } }]
          : []),
        { command: "appearance.assign", params: { bodies: view.highlight, color: "#e8542c", opacity: 1 } },
      ],
    }),
  );
  await execFileAsync(
    solidcraftBin,
    [
      "snapshot",
      scriptPath,
      "--in",
      stpPath,
      "--out",
      outPng,
      "--width",
      String(width),
      "--height",
      String(height),
      "--no-grid",
      "--no-axes",
      "--camera",
      JSON.stringify(view.camera),
    ],
    { windowsHide: true, maxBuffer: 16 * 1024 * 1024 },
  );
}

/// 只渲染有高亮实体的工序，最多同时跑 RENDER_CONCURRENCY 个；返回工序号 → 出图路径。
export function renderOperationViews(
  solidcraftBin: string,
  stpPath: string,
  bodyNames: string[],
  views: ReadonlyMap<string, OperationView>,
  size: [number, number],
  outDir: string,
): Map<string, Promise<string>> {
  fs.mkdirSync(outDir, { recursive: true });
  const renders = new Map<string, Promise<string>>();
  for (const [opCode, view] of views) {
    if (!view.highlight.length) continue;
    const fileCode = createHash("sha256").update(opCode).digest("hex").slice(0, 16);
    const outPng = path.join(outDir, `${fileCode}.png`);
    const render = acquireRenderSlot()
      .then(() => renderOperationView(solidcraftBin, stpPath, bodyNames, view, size, outPng))
      .then(() => outPng)
      .finally(releaseRenderSlot);
    renders.set(opCode, render);
  }
  return renders;
}
