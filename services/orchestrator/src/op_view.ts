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
  process_only?: boolean;
  highlight: string[];
  /// 前序工序已装上的实体作背景；其余尚未装配的实体隐藏。
  context: string[];
  callouts: CalloutPlacementDto[];
  active_bboxes_px: Rect[];
}

/// 与 solidcraft 标准 iso 视角（右前上方）一致，和整机图朝向相同。
const ISO_YAW = -Math.PI / 4;
const ISO_PITCH = Math.atan(1 / Math.SQRT2);
const MAX_CALLOUTS = 6;
const MAX_PROCESS_CALLOUTS = 20;
const CALLOUT_CLUSTER_RADIUS_PX = 28;
const BOX_W = 152;
const BOX_H = 36;
const BOX_LEFT = 24;
const MODEL_LEFT = 200;
const MARGIN = 24;
const CALLOUT_GUTTER_RATIO = 0.14;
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

function calloutLabel(bomName: string, suffix = ""): string {
  const name = Array.from(bomName.trim());
  const suffixLength = Array.from(suffix).length;
  const maxNameLength = Math.max(0, MAX_CALLOUT_LABEL_CODEPOINTS - suffixLength);
  if (name.length <= maxNameLength) return `${name.join("")}${suffix}`;
  if (maxNameLength === 0) return suffix;
  return `${maxNameLength === 1 ? "" : name.slice(0, maxNameLength - 1).join("")}…${suffix}`;
}

type RailSide = "left" | "right" | "top" | "bottom";
export type CalloutAnchor = { label: string; anchor: [number, number] };
type SolverCallout = CalloutAnchor & { index: number; rail: RailSide; box_rect_px: Rect };

function projectSlots(targets: number[], lo: number, hi: number, minPitch: number): number[] {
  const n = targets.length;
  if (n === 0) return [];
  if (n === 1) return [Math.min(Math.max(targets[0]!, lo), hi)];
  const avail = Math.max(hi - lo, 1);
  const pitch = Math.min(minPitch, avail / Math.max(n - 1, 1));
  const slots = targets.map((target, i) =>
    Math.min(Math.max(target, lo + i * pitch), hi - (n - 1 - i) * pitch));
  for (let i = 1; i < n; i += 1) {
    if (slots[i]! < slots[i - 1]! + pitch) slots[i] = slots[i - 1]! + pitch;
  }
  if (slots[n - 1]! > hi) {
    slots[n - 1] = hi;
    for (let i = n - 2; i >= 0; i -= 1) {
      if (slots[i]! > slots[i + 1]! - pitch) slots[i] = slots[i + 1]! - pitch;
    }
  }
  return slots;
}

function nearestRail([x, y]: [number, number], width: number, height: number): RailSide {
  const nx = x / Math.max(width, 1);
  const ny = y / Math.max(height, 1);
  if (nx < ny && nx < 1 - ny) return "left";
  if (nx >= ny && nx >= 1 - ny) return "right";
  if (ny <= nx && ny < 1 - nx) return "top";
  return "bottom";
}

export function solveFourQuadrantCallouts(
  size: [number, number],
  anchors: CalloutAnchor[],
): CalloutPlacementDto[] {
  const [width, height] = size;
  const gutterW = Math.max(120, width * CALLOUT_GUTTER_RATIO);
  const gutterH = Math.max(72, height * CALLOUT_GUTTER_RATIO);
  const boxW = Math.min(Math.max(110, gutterW - 16), gutterW - 8);
  const boxH = 34;
  const gap = 12;
  const buckets: Record<RailSide, Array<CalloutAnchor & { index: number }>> = {
    left: [], right: [], top: [], bottom: [],
  };
  anchors.forEach((anchor, index) => buckets[nearestRail(anchor.anchor, width, height)].push({ ...anchor, index }));
  const placed: SolverCallout[] = [];
  const yLo = gutterH + boxH * 0.5 + 4;
  const yHi = height - gutterH - boxH * 0.5 - 4;
  for (const side of ["left", "right"] as const) {
    const items = buckets[side].sort((a, b) => a.anchor[1] - b.anchor[1] || a.anchor[0] - b.anchor[0]);
    const ys = projectSlots(items.map((item) => item.anchor[1]), yLo, yHi, boxH + gap);
    const x1 = side === "left" ? 8 : width - 8 - boxW;
    items.forEach((item, index) => placed.push({
      ...item, rail: side,
      box_rect_px: [x1, ys[index]! - boxH * 0.5, x1 + boxW, ys[index]! + boxH * 0.5],
    }));
  }
  const xLo = gutterW + boxW * 0.5 + 6;
  const xHi = width - gutterW - boxW * 0.5 - 6;
  for (const side of ["top", "bottom"] as const) {
    const items = buckets[side].sort((a, b) => a.anchor[0] - b.anchor[0] || a.anchor[1] - b.anchor[1]);
    if (items.length === 0) continue;
    const availW = Math.max(xHi - xLo, 40);
    const boxWidth = Math.min(boxW, Math.max(78, (availW - (items.length - 1) * gap) / items.length));
    const xs = projectSlots(items.map((item) => item.anchor[0]), xLo, xHi, boxWidth + gap);
    const y1 = side === "top" ? 8 : height - 8 - boxH;
    items.forEach((item, index) => placed.push({
      ...item, rail: side,
      box_rect_px: [xs[index]! - boxWidth * 0.5, y1, xs[index]! + boxWidth * 0.5, y1 + boxH],
    }));
  }
  const attachment = (callout: SolverCallout): [number, number] => [
    Math.min(Math.max(callout.anchor[0], callout.box_rect_px[0]), callout.box_rect_px[2]),
    Math.min(Math.max(callout.anchor[1], callout.box_rect_px[1]), callout.box_rect_px[3]),
  ];
  const intersects = (a: SolverCallout, b: SolverCallout): boolean => {
    const p = a.anchor;
    const p2 = attachment(a);
    const q = b.anchor;
    const q2 = attachment(b);
    const cross = (u: [number, number], v: [number, number], w: [number, number]) =>
      (v[0] - u[0]) * (w[1] - u[1]) - (v[1] - u[1]) * (w[0] - u[0]);
    const on = (u: [number, number], v: [number, number], w: [number, number]) =>
      Math.min(u[0], v[0]) - 1e-6 <= w[0] && w[0] <= Math.max(u[0], v[0]) + 1e-6 &&
      Math.min(u[1], v[1]) - 1e-6 <= w[1] && w[1] <= Math.max(u[1], v[1]) + 1e-6;
    const [d1, d2, d3, d4] = [cross(p, p2, q), cross(p, p2, q2), cross(q, q2, p), cross(q, q2, p2)];
    if (((d1 > 1e-6 && d2 < -1e-6) || (d1 < -1e-6 && d2 > 1e-6)) &&
        ((d3 > 1e-6 && d4 < -1e-6) || (d3 < -1e-6 && d4 > 1e-6))) return true;
    return (Math.abs(d1) <= 1e-6 && on(p, p2, q)) ||
      (Math.abs(d2) <= 1e-6 && on(p, p2, q2)) ||
      (Math.abs(d3) <= 1e-6 && on(q, q2, p)) ||
      (Math.abs(d4) <= 1e-6 && on(q, q2, p2));
  };
  for (let pass = 0; pass < placed.length * 2; pass += 1) {
    let swapped = false;
    for (let i = 0; i < placed.length; i += 1) {
      for (let j = i + 1; j < placed.length; j += 1) {
        if (intersects(placed[i]!, placed[j]!)) {
          [placed[i]!.box_rect_px, placed[j]!.box_rect_px] =
            [placed[j]!.box_rect_px, placed[i]!.box_rect_px];
          [placed[i]!.rail, placed[j]!.rail] = [placed[j]!.rail, placed[i]!.rail];
          swapped = true;
        }
      }
    }
    if (!swapped) break;
  }
  placed.sort((a, b) => a.index - b.index);
  const result = placed.map(({ label, anchor, box_rect_px }, index) => ({
    id: `callout_${index + 1}`, label, anchor_px: anchor, box_rect_px, visible: true,
  }));
  const crossings = countSegmentCrossings(result);
  if (crossings > 0) {
    throw new Error(`Four-quadrant callout solver left ${crossings} leader-line crossing(s)`);
  }
  return result;
}

/// 按工序类型选择相机；工位高亮可由实体或合成锚点驱动。
export function planOperationView(
  bodies: EvalBody[],
  slice: Pick<OperationSliceDto, "active_parts" | "historical_occurrences">,
  [width, height]: [number, number],
  highlightParts?: HighlightPart[],
): OperationView {
  const processOnly = slice.active_parts.length === 0;
  const plannedParts = slice.active_parts.length > 0
    ? slice.active_parts.map((part) => ({
        part_code: part.part_code,
        bom_name: part.bom_name,
        occurrences: part.occurrences,
        anchors_mm: [] as Vec3[],
        label: calloutLabel(part.bom_name, `×${formatBomQty(part.station_qty ?? part.bom_qty)}`),
      }))
    : (highlightParts ?? []).map((part) => ({
        part_code: part.part_code,
        bom_name: part.bom_name,
        occurrences: part.occurrences,
        anchors_mm: part.anchors_mm ?? [],
        label: calloutLabel(part.bom_name),
      }));
  const boxes = new Map<string, { min: Vec3; max: Vec3 }>();
  for (const body of bodies) {
    if (body.bbox) boxes.set(body.name, body.bbox);
  }
  const yaw = processOnly ? 0 : ISO_YAW;
  const viewPitch = processOnly ? Math.PI / 2 : ISO_PITCH;
  const { forward, right, up } = basis(yaw, viewPitch);
  const partBodies = plannedParts.map((part) => [...new Set(part.occurrences.filter((name) => boxes.has(name)))]);
  const highlight = [...new Set(partBodies.flat())];
  const lit = new Set(highlight);
  const context = [...new Set(slice.historical_occurrences.filter((name) => boxes.has(name) && !lit.has(name)))];
  const bodyTargets = highlight.map((name) => center(boxes.get(name)!));
  const anchorTargets = processOnly ? plannedParts.flatMap((part) => part.anchors_mm) : [];
  const hasTargets = bodyTargets.length > 0 || anchorTargets.length > 0;

  const whole = screenExtent([...boxes.values()].flatMap(corners), right, up);
  const focusPoints = hasTargets
    ? [...highlight.flatMap((name) => corners(boxes.get(name)!)), ...anchorTargets]
    : [...boxes.values()].flatMap(corners);
  const focus = screenExtent(focusPoints, right, up);
  const region: Rect = hasTargets
    ? [MODEL_LEFT, MARGIN, width - MARGIN, height - MARGIN]
    : [MARGIN, MARGIN, width - MARGIN, height - MARGIN];
  const regionW = region[2] - region[0];
  const regionH = region[3] - region[1];
  const fit = (e: typeof whole) => Math.min(regionW / Math.max(e.rMax - e.rMin, 1e-6), regionH / Math.max(e.uMax - e.uMin, 1e-6));
  const scale = Math.min(fit(focus), fit(whole) / MIN_CONTEXT);

  const focusCenter3d = focusPoints.length
    ? focusPoints.reduce((acc, p) => add(acc, p, 1 / focusPoints.length), [0, 0, 0] as Vec3)
    : [0, 0, 0] as Vec3;
  const targetR = (focus.rMin + focus.rMax) / 2 - ((region[0] + region[2]) / 2 - width / 2) / scale;
  const targetU = (focus.uMin + focus.uMax) / 2 - (height / 2 - (region[1] + region[3]) / 2) / scale;
  const target = add(add(add([0, 0, 0], forward, dot(focusCenter3d, forward)), right, targetR), up, targetU);
  const project = (p: Vec3): [number, number] => [
    width / 2 + (dot(p, right) - targetR) * scale,
    height / 2 - (dot(p, up) - targetU) * scale,
  ];
  const camera: OrbitCamera = { target, yaw, pitch: viewPitch, distance: height / (0.8 * scale) };

  const anchors: Array<{ partIndex: number; label: string; anchor: [number, number]; count: number }> = [];
  if (processOnly) {
    plannedParts.forEach((part, partIndex) => {
      const points = [
        ...partBodies[partIndex]!.map((name) => center(boxes.get(name)!)),
        ...part.anchors_mm,
      ];
      for (const point of points) {
        const projected = project(point);
        const cluster = anchors.find((item) =>
          Math.hypot(item.anchor[0] - projected[0], item.anchor[1] - projected[1]) < CALLOUT_CLUSTER_RADIUS_PX,
        );
        if (cluster) {
          const count = cluster.count + 1;
          cluster.anchor = [
            (cluster.anchor[0] * cluster.count + projected[0]) / count,
            (cluster.anchor[1] * cluster.count + projected[1]) / count,
          ];
          cluster.count = count;
        } else {
          anchors.push({ partIndex, label: part.label, anchor: projected, count: 1 });
        }
      }
    });
    anchors.sort((a, b) => a.anchor[1] - b.anchor[1] || a.anchor[0] - b.anchor[0] || a.partIndex - b.partIndex);
    anchors.splice(MAX_PROCESS_CALLOUTS);
    anchors.forEach((item, index) => {
      item.label = calloutLabel(`${index + 1} ${plannedParts[item.partIndex]!.bom_name}`);
      item.anchor = [Math.round(item.anchor[0]), Math.round(item.anchor[1])];
    });
  } else {
    plannedParts.forEach((part, idx) => {
      const first = partBodies[idx]![0];
      if (!first || anchors.length >= MAX_CALLOUTS) return;
      const [x, y] = project(center(boxes.get(first)!));
      if (anchors.some((a) => Math.hypot(a.anchor[0] - x, a.anchor[1] - y) < 6)) return;
      anchors.push({ partIndex: idx, label: part.label, anchor: [Math.round(x), Math.round(y)], count: 1 });
    });
    anchors.sort((a, b) => a.anchor[1] - b.anchor[1]);
  }
  const availableHeight = Math.max(BOX_H, height - MARGIN * 2);
  const gap = anchors.length > 1 ? Math.min(6, availableHeight / (anchors.length * 3)) : 0;
  const boxHeight = Math.min(BOX_H, (availableHeight - gap * Math.max(anchors.length - 1, 0)) / Math.max(anchors.length, 1));
  const pitch = boxHeight + gap;
  const top = Math.max(MARGIN, (height - (boxHeight * anchors.length + gap * Math.max(anchors.length - 1, 0))) / 2);
  const callouts: CalloutPlacementDto[] = processOnly && anchors.length > 0
    ? solveFourQuadrantCallouts([width, height], anchors)
    : anchors.map(({ label, anchor }, index) => ({
        id: `callout_${index + 1}`,
        label,
        anchor_px: anchor,
        box_rect_px: [BOX_LEFT, Math.round(top + index * pitch), BOX_LEFT + BOX_W, Math.round(top + index * pitch + boxHeight)],
        visible: true,
      }));

  const active_bboxes_px: Rect[] = [];
  if (highlight.length && !processOnly) {
    const [x0, y0] = project(add(add([0, 0, 0], right, focus.rMin), up, focus.uMax));
    const [x1, y1] = project(add(add([0, 0, 0], right, focus.rMax), up, focus.uMin));
    active_bboxes_px.push([Math.floor(x0), Math.floor(y0), Math.ceil(x1), Math.ceil(y1)]);
  }
  return { camera, process_only: processOnly, highlight, context, callouts, active_bboxes_px };
}

export function operationViewCommands(view: OperationView, bodyNames: string[]): Array<Record<string, unknown>> {
  const shown = new Set([...view.highlight, ...view.context]);
  const hidden = bodyNames.filter((name) => !shown.has(name));
  return [
    ...(hidden.length ? [{ command: "browser.visibility", params: { items: hidden, visible: false } }] : []),
    ...(view.context.length
      ? [{
          command: "appearance.assign",
          params: {
            bodies: view.context,
            color: view.process_only ? "#c9ced6" : "#b8c0ca",
            opacity: view.process_only ? 1 : 0.3,
          },
        }]
      : []),
    ...(view.highlight.length
      ? [{ command: "appearance.assign", params: { bodies: view.highlight, color: "#e8542c", opacity: 1 } }]
      : []),
  ];
}

export async function renderOperationView(
  solidcraftBin: string,
  stpPath: string,
  bodyNames: string[],
  view: OperationView,
  [width, height]: [number, number],
  outPng: string,
): Promise<void> {
  const scriptPath = `${outPng}.script.json`;
  fs.writeFileSync(
    scriptPath,
    JSON.stringify({ commands: operationViewCommands(view, bodyNames) }),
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

/// 只渲染有高亮实体或锚点标注的工序，最多同时跑 RENDER_CONCURRENCY 个。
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
    if (!view.highlight.length && !view.callouts.length) continue;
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
