import { execFile } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { promisify } from "node:util";
import { munkres } from "munkres";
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
  proxy_bodies?: string[];
  anchor_proxies?: Array<{ anchor_mm: Vec3; body: string }>;
  cutaway?: string[];
  /// 前序工序已装上的实体作背景；其余尚未装配的实体隐藏。
  context: string[];
  callouts: CalloutPlacementDto[];
  active_bboxes_px: Rect[];
}

export type ProcessViewDirection =
  | "positive-z"
  | "negative-z"
  | "positive-x"
  | "negative-x"
  | "positive-y"
  | "negative-y"
  | "iso";

export interface ProcessViewDirectionScores {
  positiveZ: number;
  negativeZ: number;
  positiveX: number;
  negativeX: number;
  positiveY: number;
  negativeY: number;
}

export type ProcessViewPickHit = { body?: string | null; point?: Vec3 | null; depth?: number | null };
export interface ProcessViewProbeTarget {
  kind: "body" | "anchor";
  point: Vec3;
  samples?: Vec3[];
  body?: string;
  bbox?: { min: Vec3; max: Vec3 };
  proxy_body?: string;
}
export interface ProcessViewPickSample {
  target: ProcessViewProbeTarget;
  targetId?: number;
  samplePoint?: Vec3;
  hit: ProcessViewPickHit | null;
  origin: Vec3;
  dir: Vec3;
}
export type ProcessViewDirectionKey = Exclude<ProcessViewDirection, "iso">;

export interface ProcessViewDirectionMeasurement {
  scores: ProcessViewDirectionScores;
  cutawayByDirection?: Partial<Record<ProcessViewDirectionKey, string[]>>;
  firstHits: Record<ProcessViewDirectionKey, Array<{
    kind: "body" | "anchor";
    target: Vec3;
    body: string;
    point: Vec3 | null;
    depth: number | null;
  }>>;
}

/// 与 solidcraft 标准 iso 视角（右前上方）一致，和整机图朝向相同。
const ISO_YAW = -Math.PI / 4;
const ISO_PITCH = Math.atan(1 / Math.SQRT2);
const MAX_CALLOUTS = 6;
const MAX_PROCESS_CALLOUTS = 20;
const MAX_DIRECTION_PROBE_TARGETS = 40;
const MAX_VIEW_PICK_RAYS = 120;
// Exact B-Rep picks cost seconds per ray on dense assemblies and independent rays
// never interact, so fan chunks out across parallel solidcraft processes.
const VIEW_PROBE_PARALLELISM = Math.max(1, Number(process.env.SOP_VIEW_PROBE_PARALLELISM ?? 6) || 6);
// Bounds pathological split-retry recovery; normal probing takes seconds per chunk.
// SOP_VIEW_PROBE_TIMEOUT_MS overrides the ten-minute default but is clamped to at
// least one minute; unset or unparsable values fall back to the default.
const VIEW_PROBE_DEADLINE_MS = Math.min(2_147_483_647, Math.max(60_000, Math.floor(Number(process.env.SOP_VIEW_PROBE_TIMEOUT_MS ?? 600_000) || 600_000)));

export interface ProcessCalloutCluster {
  count: number;
  partCounts: ReadonlyMap<number, number>;
}

export interface MergeableProcessCalloutCluster extends ProcessCalloutCluster {
  anchor: [number, number];
  radius: number;
  member_anchors_px?: [number, number][];
}

export function selectProcessCalloutClusters<T extends ProcessCalloutCluster>(
  clusters: T[],
  partCount: number,
  limit: number,
): T[] {
  const selected: T[] = [];
  for (let partIndex = 0; partIndex < partCount && selected.length < limit; partIndex += 1) {
    if (selected.some((cluster) => cluster.partCounts.has(partIndex))) continue;
    const candidate = clusters
      .filter((cluster) => cluster.partCounts.has(partIndex) && !selected.includes(cluster))
      .sort((a, b) =>
        (b.partCounts.get(partIndex) ?? 0) - (a.partCounts.get(partIndex) ?? 0) ||
        clusters.indexOf(a) - clusters.indexOf(b),
      )[0];
    if (candidate) selected.push(candidate);
  }
  for (const cluster of [...clusters].sort((a, b) =>
    b.count - a.count || clusters.indexOf(a) - clusters.indexOf(b),
  )) {
    if (selected.length >= limit) break;
    if (!selected.includes(cluster)) selected.push(cluster);
  }
  return selected;
}

export function mergeProcessCalloutClusters<T extends MergeableProcessCalloutCluster>(clusters: T[]): T[] {
  const merged = [...clusters];
  let changed = true;
  while (changed) {
    changed = false;
    for (let i = 0; i < merged.length && !changed; i += 1) {
      for (let j = i + 1; j < merged.length; j += 1) {
        const a = merged[i]!;
        const b = merged[j]!;
        const samePixel =
          Math.round(a.anchor[0]) === Math.round(b.anchor[0]) &&
          Math.round(a.anchor[1]) === Math.round(b.anchor[1]);
        if (!samePixel && Math.hypot(a.anchor[0] - b.anchor[0], a.anchor[1] - b.anchor[1]) >= Math.min(a.radius, b.radius)) {
          continue;
        }
        const count = a.count + b.count;
        const partCounts = new Map(a.partCounts);
        for (const [partIndex, memberCount] of b.partCounts) {
          partCounts.set(partIndex, (partCounts.get(partIndex) ?? 0) + memberCount);
        }
        merged[i] = {
          ...a,
          anchor: [
            (a.anchor[0] * a.count + b.anchor[0] * b.count) / count,
            (a.anchor[1] * a.count + b.anchor[1] * b.count) / count,
          ],
          count,
          radius: Math.min(a.radius, b.radius),
          partCounts,
          member_anchors_px: [
            ...(a.member_anchors_px ?? []),
            ...(b.member_anchors_px ?? []),
          ],
        };
        merged.splice(j, 1);
        changed = true;
        break;
      }
    }
  }
  return merged;
}

const CALLOUT_CLUSTER_RADIUS_PX = 24;
const ANCHOR_ONLY_CALLOUT_CLUSTER_RADIUS_PX = 16;
const BOX_W = 152;
const BOX_H = 36;
const BOX_PITCH = 70;
const BOX_LEFT = 24;
const MODEL_LEFT = 200;
const MARGIN = 24;
const CALLOUT_GUTTER_RATIO = 0.14;
const MAX_CALLOUT_LABEL_CODEPOINTS = 8;
const PROCESS_CONTEXT_FIT = 0.8;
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

export function chooseProcessViewDirection(
  scores: ProcessViewDirectionScores,
  cutawayByDirection: Partial<Record<ProcessViewDirectionKey, string[]>> = {},
): ProcessViewDirection {
  const choices: Array<[ProcessViewDirectionKey, number]> = [
    ["positive-z", scores.positiveZ],
    ["negative-z", scores.negativeZ],
    ["positive-x", scores.positiveX],
    ["negative-x", scores.negativeX],
    ["positive-y", scores.positiveY],
    ["negative-y", scores.negativeY],
  ];
  const best = choices.reduce((winner, choice) => {
    if (choice[1] > winner[1]) return choice;
    if (choice[1] < winner[1]) return winner;
    const winnerCount = cutawayByDirection[winner[0]]?.length ?? 0;
    const choiceCount = cutawayByDirection[choice[0]]?.length ?? 0;
    return choiceCount < winnerCount ? choice : winner;
  });
  return best[1] > 0 ? best[0] : "iso";
}

function processViewAngles(direction: ProcessViewDirection) {
  switch (direction) {
    case "positive-z": return { yaw: 0, pitch: Math.PI / 2 };
    case "negative-z": return { yaw: Math.PI, pitch: -Math.PI / 2 };
    case "positive-x": return { yaw: -Math.PI / 2, pitch: 0 };
    case "negative-x": return { yaw: Math.PI / 2, pitch: 0 };
    case "positive-y": return { yaw: Math.PI, pitch: 0 };
    case "negative-y": return { yaw: 0, pitch: 0 };
    case "iso": return { yaw: ISO_YAW, pitch: ISO_PITCH };
  }
}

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

export function layoutActivePartCallouts(
  height: number,
  anchors: Array<{ label: string; anchor: [number, number] }>,
): CalloutPlacementDto[] {
  const top = Math.round((height - (anchors.length - 1) * BOX_PITCH - BOX_H) / 2);
  const slots: Rect[] = anchors.map((_, index) => [
    BOX_LEFT,
    top + index * BOX_PITCH,
    BOX_LEFT + BOX_W,
    top + index * BOX_PITCH + BOX_H,
  ]);
  const build = (order: number[]): CalloutPlacementDto[] =>
    anchors.map(({ label, anchor }, index) => ({
      id: `callout_${index + 1}`,
      label,
      anchor_px: anchor,
      box_rect_px: slots[order[index]!]!,
      visible: true,
    }));
  let callouts = build(anchors.map((_, index) => index));
  if (countSegmentCrossings(callouts) > 0) {
    callouts = permutations(anchors.length)
      .map(build)
      .reduce((best, next) => (countSegmentCrossings(next) < countSegmentCrossings(best) ? next : best));
  }
  return callouts;
}

function normalizedBodyName(name: string): string {
  return name.replace(/\s+\(stp:.*$/, "");
}

export function resolveSupportingBodyProxies(
  bodies: EvalBody[],
  installedOccurrences: string[],
  highlightParts: HighlightPart[],
  envelopeOccurrences: ReadonlySet<string>,
): Array<{ anchor_mm: Vec3; body: string }> {
  const installed = new Set(installedOccurrences.map(normalizedBodyName));
  const envelopes = new Set([...envelopeOccurrences].map(normalizedBodyName));
  const candidates = bodies.flatMap((body) => body.bbox &&
    installed.has(normalizedBodyName(body.name)) &&
    !envelopes.has(normalizedBodyName(body.name))
    ? [{
        name: body.name,
        bbox: body.bbox,
        volume: body.bbox.max.reduce((volume, max, axis) => volume * Math.max(0, max - body.bbox!.min[axis]!), 1),
      }]
    : []);
  const distanceToBox = (point: Vec3, box: { min: Vec3; max: Vec3 }) =>
    Math.hypot(...point.map((value, axis) => Math.max(box.min[axis]! - value, 0, value - box.max[axis]!)));
  const proxies: Array<{ anchor_mm: Vec3; body: string }> = [];
  for (const part of highlightParts) {
    if (part.occurrences.some((name) => candidates.some((body) => normalizedBodyName(body.name) === normalizedBodyName(name)))) continue;
    for (const anchor of part.anchors_mm ?? []) {
      const containing = candidates
        .filter(({ bbox }) => anchor.every((value, axis) => value >= bbox.min[axis]! - 2 && value <= bbox.max[axis]! + 2))
        .sort((a, b) => a.volume - b.volume)[0];
      const nearest = containing ?? candidates
        .map((body) => ({ body, distance: distanceToBox(anchor, body.bbox) }))
        .filter(({ distance }) => distance <= 10)
        .sort((a, b) => a.distance - b.distance || a.body.volume - b.body.volume)[0]?.body;
      if (nearest) proxies.push({ anchor_mm: anchor, body: nearest.name });
    }
  }
  return proxies;
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

const PROCESS_VIEW_AXES = [
  { direction: "positive-z", axis: 2, sign: 1 },
  { direction: "negative-z", axis: 2, sign: -1 },
  { direction: "positive-x", axis: 0, sign: 1 },
  { direction: "negative-x", axis: 0, sign: -1 },
  { direction: "positive-y", axis: 1, sign: 1 },
  { direction: "negative-y", axis: 1, sign: -1 },
] as const satisfies ReadonlyArray<{ direction: Exclude<ProcessViewDirection, "iso">; axis: 0 | 1 | 2; sign: 1 | -1 }>;

function processViewTargetKey(target: ProcessViewProbeTarget, targetId?: number): string {
  return targetId === undefined
    ? `${target.kind}:${target.body ?? ""}:${target.proxy_body ?? ""}:${target.point.join(",")}`
    : `target:${targetId}`;
}

function processViewSampleDepths(sample: ProcessViewPickSample): { targetDepth: number; hitDepth: number } | undefined {
  const { hit, origin, dir, samplePoint, target } = sample;
  if (!hit) return undefined;
  const directionLength = Math.hypot(...dir);
  if (directionLength === 0) return undefined;
  const rayDepth = (point: Vec3) =>
    dot(point.map((coordinate, index) => coordinate - origin[index]!) as Vec3, dir) / directionLength;
  const targetDepth = rayDepth(samplePoint ?? target.point);
  const hitDepth = hit.point ? rayDepth(hit.point) : hit.depth;
  if (typeof hitDepth !== "number" || !Number.isFinite(hitDepth) || !Number.isFinite(targetDepth)) return undefined;
  return { targetDepth, hitDepth };
}

function isTargetBodyHit(target: ProcessViewProbeTarget, hit: ProcessViewPickHit | null): boolean {
  const hitBodyName = typeof hit?.body === "string" ? normalizedBodyName(hit.body) : undefined;
  return Boolean(hitBodyName && (
    (target.body !== undefined && hitBodyName === normalizedBodyName(target.body)) ||
    (target.proxy_body !== undefined && hitBodyName === normalizedBodyName(target.proxy_body))
  ));
}

function isProcessViewSampleOccluded(sample: ProcessViewPickSample): boolean {
  if (!sample.hit || isTargetBodyHit(sample.target, sample.hit)) return false;
  const depths = processViewSampleDepths(sample);
  return Boolean(depths && depths.hitDepth < depths.targetDepth - 3);
}

function visibleProcessViewTargets(samples: ProcessViewPickSample[], hasCutaway: boolean): Set<string> {
  const visibleTargets = new Set<string>();
  for (const sample of samples) {
    const targetKey = processViewTargetKey(sample.target, sample.targetId);
    if (!sample.hit) {
      if (sample.target.kind === "anchor" && hasCutaway) visibleTargets.add(targetKey);
      continue;
    }
    if (isTargetBodyHit(sample.target, sample.hit)) {
      visibleTargets.add(targetKey);
      continue;
    }
    if (sample.target.kind !== "anchor") continue;
    const depths = processViewSampleDepths(sample);
    if (depths && depths.hitDepth >= depths.targetDepth - 3) visibleTargets.add(targetKey);
  }
  return visibleTargets;
}

export function scoreProcessViewPickHits(
  hitsByDirection: Record<Exclude<ProcessViewDirection, "iso">, ProcessViewPickSample[]>,
  _envelopeBodies: ReadonlySet<string>,
  cutawayByDirection: Partial<Record<ProcessViewDirectionKey, string[]>> = {},
): ProcessViewDirectionScores {
  const score = (direction: ProcessViewDirectionKey) =>
    visibleProcessViewTargets(hitsByDirection[direction], (cutawayByDirection[direction]?.length ?? 0) > 0).size;
  return {
    positiveZ: score("positive-z"),
    negativeZ: score("negative-z"),
    positiveX: score("positive-x"),
    negativeX: score("negative-x"),
    positiveY: score("positive-y"),
    negativeY: score("negative-y"),
  };
}

export function processViewProbeTargets(
  view: OperationView,
  size: [number, number],
  bodies: EvalBody[],
  highlightParts: HighlightPart[],
): ProcessViewProbeTarget[] {
  const highlighted = new Set(view.highlight.map(normalizedBodyName));
  const bodyTargets = bodies
    .filter((body): body is EvalBody & { bbox: NonNullable<EvalBody["bbox"]> } =>
      Boolean(body.bbox && highlighted.has(normalizedBodyName(body.name))),
    )
    .map((body) => {
      const point = center(body.bbox);
      const tetrahedralCorners: Array<[number, number, number]> = [
        [body.bbox.min[0], body.bbox.min[1], body.bbox.min[2]],
        [body.bbox.max[0], body.bbox.max[1], body.bbox.min[2]],
        [body.bbox.max[0], body.bbox.min[1], body.bbox.max[2]],
        [body.bbox.min[0], body.bbox.max[1], body.bbox.max[2]],
      ];
      return {
        kind: "body" as const,
        point,
        samples: [point, ...tetrahedralCorners.map((corner) => [
          point[0] + (corner[0] - point[0]) * 0.5,
          point[1] + (corner[1] - point[1]) * 0.5,
          point[2] + (corner[2] - point[2]) * 0.5,
        ] as Vec3)],
        body: body.name,
        bbox: body.bbox,
      };
    });
  const { right, up } = basis(view.camera.yaw, view.camera.pitch);
  const scale = size[1] / (0.8 * view.camera.distance);
  const targetR = dot(view.camera.target, right);
  const targetU = dot(view.camera.target, up);
  const project = (point: Vec3): [number, number] => [
    size[0] / 2 + (dot(point, right) - targetR) * scale,
    size[1] / 2 - (dot(point, up) - targetU) * scale,
  ];
  const projected = (point: Vec3) => project(point);
  bodyTargets.sort((a, b) => {
    const pointA = projected(a.point);
    const pointB = projected(b.point);
    return pointA[1] - pointB[1] || pointA[0] - pointB[0];
  });
  const clusters: Array<{ anchor: [number, number]; point: Vec3; radius: number; proxy_body?: string }> = [];
  for (const part of highlightParts) {
    const bodyBacked = part.occurrences.some((name) => highlighted.has(normalizedBodyName(name)));
    const radius = bodyBacked ? CALLOUT_CLUSTER_RADIUS_PX : ANCHOR_ONLY_CALLOUT_CLUSTER_RADIUS_PX;
    for (const point of part.anchors_mm ?? []) {
      const pointOnScreen = project(point);
      const proxyBody = view.anchor_proxies?.find((proxy) =>
        proxy.anchor_mm.every((coordinate, axis) => coordinate === point[axis]),
      )?.body;
      const cluster = clusters.find((item) =>
        (item.proxy_body ?? undefined) === proxyBody &&
        Math.hypot(item.anchor[0] - pointOnScreen[0], item.anchor[1] - pointOnScreen[1]) <
        Math.min(item.radius, radius),
      );
      if (cluster) {
        cluster.radius = Math.min(cluster.radius, radius);
      } else {
        clusters.push({ anchor: pointOnScreen, point, radius, ...(proxyBody ? { proxy_body: proxyBody } : {}) });
      }
    }
  }
  clusters.sort((a, b) => a.anchor[1] - b.anchor[1] || a.anchor[0] - b.anchor[0]);
  const anchorTargets: ProcessViewProbeTarget[] = clusters.slice(0, MAX_PROCESS_CALLOUTS).map((cluster) => ({
    kind: "anchor",
    point: cluster.point,
    ...(cluster.proxy_body ? { proxy_body: cluster.proxy_body } : {}),
  }));
  const sample = <T,>(points: T[], count: number) => {
    if (count >= points.length) return points;
    return Array.from({ length: count }, (_, index) =>
      points[Math.floor((index + 0.5) * points.length / count)]!,
    );
  };
  const initialBodyCount = bodyTargets.length && anchorTargets.length
    ? Math.min(2, bodyTargets.length)
    : Math.min(MAX_DIRECTION_PROBE_TARGETS, bodyTargets.length);
  const initialAnchorCount = Math.min(anchorTargets.length, MAX_DIRECTION_PROBE_TARGETS - initialBodyCount);
  const remaining = MAX_DIRECTION_PROBE_TARGETS - initialBodyCount - initialAnchorCount;
  const additionalBodyCount = Math.min(remaining, bodyTargets.length - initialBodyCount);
  const bodyCount = initialBodyCount + additionalBodyCount;
  const anchorCount = initialAnchorCount + Math.min(
    remaining - additionalBodyCount,
    anchorTargets.length - initialAnchorCount,
  );
  const sampledTargets = [...sample(bodyTargets, bodyCount), ...sample(anchorTargets, anchorCount)];
  return [...new Map(sampledTargets.map((target) => [`${target.kind}:${target.body ?? ""}:${target.point.join(",")}`, target])).values()];
}

export function collectProcessViewCutawayBodies(
  samples: ProcessViewPickSample[],
  {
    bodyNames,
    highlightBodies,
    envelopeBodies,
  }: {
    bodyNames: ReadonlySet<string>;
    highlightBodies: ReadonlySet<string>;
    envelopeBodies: ReadonlySet<string>;
  },
): string[] {
  const knownBodies = new Set([...bodyNames].map(normalizedBodyName));
  const highlighted = new Set([
    ...highlightBodies,
    ...samples.flatMap(({ target }) => [target.body, target.proxy_body].filter((body): body is string => Boolean(body))),
  ].map(normalizedBodyName));
  const envelopes = new Set([...envelopeBodies].map(normalizedBodyName));
  const blockedTargets = new Map<string, Set<string>>();
  for (const sample of samples) {
    const hit = sample.hit;
    const body = typeof hit?.body === "string" ? hit.body : undefined;
    if (!hit || !body || !bodyNames.has(body)) continue;
    const normalized = normalizedBodyName(body);
    if (!knownBodies.has(normalized) || highlighted.has(normalized) || envelopes.has(normalized)) continue;
    if (
      (sample.target.body && normalized === normalizedBodyName(sample.target.body)) ||
      (sample.target.proxy_body && normalized === normalizedBodyName(sample.target.proxy_body))
    ) continue;
    const length = Math.hypot(...sample.dir);
    if (length === 0) continue;
    const rayDepth = (point: Vec3) =>
      dot(point.map((coordinate, axis) => coordinate - sample.origin[axis]!) as Vec3, sample.dir) / length;
    const hitDepth = hit.point ? rayDepth(hit.point) : hit.depth;
    const targetDepth = rayDepth(sample.samplePoint ?? sample.target.point);
    if (typeof hitDepth !== "number" || !Number.isFinite(hitDepth) || hitDepth >= targetDepth - 3) continue;
    const targetKey = sample.targetId === undefined
      ? `${sample.target.kind}:${sample.target.body ?? ""}:${sample.target.proxy_body ?? ""}:${sample.target.point.join(",")}`
      : `target:${sample.targetId}`;
    const targets = blockedTargets.get(body) ?? new Set<string>();
    targets.add(targetKey);
    blockedTargets.set(body, targets);
  }
  return [...blockedTargets]
    .filter(([, targets]) => targets.size >= 2)
    .sort(([bodyA, targetsA], [bodyB, targetsB]) => targetsB.size - targetsA.size || bodyA.localeCompare(bodyB))
    .map(([body]) => body);
}

type ViewPickScriptRunner = (solidcraftBin: string, probePath: string, stpPath: string, signal?: AbortSignal) => Promise<string>;

const runViewPickScript: ViewPickScriptRunner = async (solidcraftBin, probePath, stpPath, signal) => {
  const { stdout } = await execFileAsync(
    solidcraftBin,
    ["run", probePath, "--in", stpPath, "--results"],
    { windowsHide: true, timeout: 180_000, maxBuffer: 16 * 1024 * 1024, signal },
  );
  return stdout;
};

async function mapWithConcurrency<T, R>(
  items: readonly T[],
  concurrency: number,
  fn: (item: T) => Promise<R>,
): Promise<R[]> {
  const results: R[] = new Array(items.length);
  let nextIndex = 0;
  const workers = Array.from({ length: Math.min(concurrency, items.length) }, async () => {
    while (nextIndex < items.length) {
      const index = nextIndex;
      nextIndex += 1;
      results[index] = await fn(items[index]!);
    }
  });
  await Promise.all(workers);
  return results;
}

export async function measureProcessViewDirection(
  solidcraftBin: string,
  stpPath: string,
  bodyNames: string[],
  bodies: EvalBody[],
  view: OperationView,
  highlightParts: HighlightPart[],
  envelopeBodies: ReadonlySet<string>,
  size: [number, number],
  runPickScript: ViewPickScriptRunner = runViewPickScript,
  parallelism: number = VIEW_PROBE_PARALLELISM,
): Promise<ProcessViewDirectionMeasurement> {
  const uniqueTargets = processViewProbeTargets(view, size, bodies, highlightParts);
  const boxedBodies = bodies.filter((body): body is EvalBody & { bbox: NonNullable<EvalBody["bbox"]> } => Boolean(body.bbox));
  const emptyHits: ProcessViewDirectionMeasurement["firstHits"] = {
    "positive-z": [], "negative-z": [], "positive-x": [],
    "negative-x": [], "positive-y": [], "negative-y": [],
  };
  const emptyScores: ProcessViewDirectionScores = {
    positiveZ: 0, negativeZ: 0, positiveX: 0, negativeX: 0, positiveY: 0, negativeY: 0,
  };
  const emptyCutaway: Partial<Record<ProcessViewDirectionKey, string[]>> = {
    "positive-z": [], "negative-z": [], "positive-x": [],
    "negative-x": [], "positive-y": [], "negative-y": [],
  };
  if (!boxedBodies.length || !uniqueTargets.length) {
    return { scores: emptyScores, firstHits: emptyHits, cutawayByDirection: emptyCutaway };
  }
  const min = [0, 1, 2].map((axis) => Math.min(...boxedBodies.map((body) => body.bbox.min[axis]!))) as Vec3;
  const max = [0, 1, 2].map((axis) => Math.max(...boxedBodies.map((body) => body.bbox.max[axis]!))) as Vec3;
  const margin = Math.max(1, ...max.map((value, axis) => value - min[axis]!)) + 1;
  const visibilityCommands = operationViewCommands(view, bodyNames)
    .filter((command) => command.command === "browser.visibility");
  const stage1Probes = uniqueTargets.map((target, targetId) => ({
    target: { ...target, point: target.point },
    targetId,
    samplePoint: target.point,
  }));
  type ProbeRay = typeof stage1Probes[number];
  const rayOffsets: Array<[number, number]> = [[0, 0], [0.37, 0.59], [-0.83, 0.47]];
  const abortController = new AbortController();
  const abortSignal = abortController.signal;
  const probeDeadline = Date.now() + VIEW_PROBE_DEADLINE_MS;
  const runPick = async (
    targets: ProbeRay[],
    axes: typeof PROCESS_VIEW_AXES[number][],
    hiddenBodies: string[] = [],
  ): Promise<{ hits: unknown[]; rays: Array<{ origin: Vec3; dir: Vec3 }> }> => {
    type RayPair = { samplePoint: Vec3; axis: typeof PROCESS_VIEW_AXES[number] };
    const pairs: RayPair[] = targets.flatMap(({ samplePoint }) =>
      axes.map((axis) => ({ samplePoint, axis })),
    );
    if (!pairs.length) return { hits: [], rays: [] };
    const fanout = Math.max(1, Math.floor(parallelism));
    const chunkSize = Math.max(1, Math.min(MAX_VIEW_PICK_RAYS, Math.ceil(pairs.length / fanout)));
    const chunks: RayPair[][] = [];
    for (let start = 0; start < pairs.length; start += chunkSize) {
      chunks.push(pairs.slice(start, start + chunkSize));
    }
    const errorTextOf = (error: unknown) => isObject(error) && typeof error.stderr === "string"
      ? error.stderr
      : error instanceof Error ? error.message : String(error);
    const runChunk = async (
      chunk: RayPair[],
    ): Promise<{ hits: unknown[]; rays: Array<{ origin: Vec3; dir: Vec3 }> }> => {
      const chunkProbePath = `${stpPath}.${randomUUID()}.view-pick.json`;
      let rays: Array<{ origin: Vec3; dir: Vec3 }> = [];
      let stdout: string | undefined;
      try {
        for (const [attempt, [offsetX, offsetY]] of rayOffsets.entries()) {
          rays = chunk.map(({ samplePoint, axis: { axis, sign } }) => {
            const origin = [...samplePoint];
            const dir: Vec3 = [0, 0, 0];
            const crossAxes = [0, 1, 2].filter((index) => index !== axis);
            origin[crossAxes[0]!] = origin[crossAxes[0]!]! + offsetX;
            origin[crossAxes[1]!] = origin[crossAxes[1]!]! + offsetY;
            origin[axis] = sign > 0 ? max[axis]! + margin : min[axis]! - margin;
            dir[axis] = sign > 0 ? -1 : 1;
            return { origin: origin as Vec3, dir };
          });
          const commands = [
            ...visibilityCommands,
            ...(hiddenBodies.length
              ? [{ command: "browser.visibility", params: { items: hiddenBodies, visible: false } }]
              : []),
            { command: "view.pick", params: { rays } },
          ];
          fs.writeFileSync(chunkProbePath, JSON.stringify({ commands }));
          const remainingMs = probeDeadline - Date.now();
          if (remainingMs <= 0) {
            throw new Error("SolidCraft view.pick direction probe exceeded its time budget");
          }
          try {
            const deadlineSignal = AbortSignal.any([abortSignal, AbortSignal.timeout(remainingMs)]);
            stdout = await runPickScript(solidcraftBin, chunkProbePath, stpPath, deadlineSignal);
            if (Date.now() > probeDeadline) {
              throw new Error("SolidCraft view.pick direction probe exceeded its time budget");
            }
            break;
          } catch (error) {
            const errorText = errorTextOf(error);
            if (!errorText.includes("no outward normal")) throw error;
            if (attempt === rayOffsets.length - 1) {
              // Rays in one chunk can need incompatible origin offsets; split so each
              // half retries independently instead of failing the whole probe.
              if (chunk.length === 1) throw error;
              const mid = Math.ceil(chunk.length / 2);
              const first = await runChunk(chunk.slice(0, mid));
              const second = await runChunk(chunk.slice(mid));
              return { hits: [...first.hits, ...second.hits], rays: [...first.rays, ...second.rays] };
            }
          }
        }
        if (stdout === undefined) throw new Error("SolidCraft did not complete the view.pick direction probe");
        const result: unknown = JSON.parse(stdout);
        const entries = Array.isArray(result)
          ? result
          : isObject(result) && Array.isArray(result.results) ? result.results : [];
        const pick = entries.find((entry) =>
          isObject(entry) && entry.frame === "rays" && Array.isArray(entry.hits),
        );
        const hits = isObject(pick) && Array.isArray(pick.hits) ? pick.hits : undefined;
        if (!hits || hits.length !== rays.length) {
          throw new Error("SolidCraft returned an incomplete view.pick result");
        }
        return { hits, rays };
      } finally {
        fs.rmSync(chunkProbePath, { force: true });
      }
    };
    const chunkResults = await mapWithConcurrency(chunks, fanout, async (chunk) => {
      if (abortSignal.aborted) throw new Error("view.pick direction probe aborted");
      try {
        return await runChunk(chunk);
      } catch (error) {
        abortController.abort();
        throw error;
      }
    });
    return {
      hits: chunkResults.flatMap((chunkResult) => chunkResult.hits),
      rays: chunkResults.flatMap((chunkResult) => chunkResult.rays),
    };
  };
  const toPickHit = (rawHit: unknown): ProcessViewPickHit | null => isObject(rawHit)
    ? {
        body: typeof rawHit.body === "string" ? rawHit.body : null,
        point: Array.isArray(rawHit.point) && rawHit.point.length === 3 ? rawHit.point as Vec3 : null,
        depth: typeof rawHit.depth === "number" ? rawHit.depth : null,
      }
    : null;
  const toPickedSamples = (
    probes: ProbeRay[],
    axes: typeof PROCESS_VIEW_AXES[number][],
    picked: { hits: unknown[]; rays: Array<{ origin: Vec3; dir: Vec3 }> },
    directionIndex: number,
  ): ProcessViewPickSample[] => probes.map((probe, sampleIndex) => {
    const index = sampleIndex * axes.length + directionIndex;
    return {
      ...probe,
      hit: toPickHit(picked.hits[index]),
      origin: picked.rays[index]!.origin,
      dir: picked.rays[index]!.dir,
    };
  });
  const toFirstHits = (samples: ProcessViewPickSample[]) => samples.map((sample) => ({
    kind: sample.target.kind,
    target: sample.samplePoint ?? sample.target.point,
    body: sample.hit?.body ?? "<no-hit>",
    point: sample.hit?.point ?? null,
    depth: sample.hit?.depth ?? null,
  }));
  const stage1Pick = await runPick(stage1Probes, [...PROCESS_VIEW_AXES]);
  const stage1SamplesByDirection: Record<ProcessViewDirectionKey, ProcessViewPickSample[]> = {
    "positive-z": [], "negative-z": [], "positive-x": [],
    "negative-x": [], "positive-y": [], "negative-y": [],
  };
  const diagnosticSamplesByDirection: Record<ProcessViewDirectionKey, ProcessViewPickSample[]> = {
    "positive-z": [], "negative-z": [], "positive-x": [],
    "negative-x": [], "positive-y": [], "negative-y": [],
  };
  const finalVisibleByDirection: Record<ProcessViewDirectionKey, Set<string>> = {
    "positive-z": new Set(), "negative-z": new Set(), "positive-x": new Set(),
    "negative-x": new Set(), "positive-y": new Set(), "negative-y": new Set(),
  };
  for (const [directionIndex, { direction }] of PROCESS_VIEW_AXES.entries()) {
    const samples = toPickedSamples(stage1Probes, [...PROCESS_VIEW_AXES], stage1Pick, directionIndex);
    stage1SamplesByDirection[direction] = samples;
    diagnosticSamplesByDirection[direction] = [...samples];
    finalVisibleByDirection[direction] = visibleProcessViewTargets(samples, false);
  }
  const stage1Scores = scoreProcessViewPickHits(stage1SamplesByDirection, envelopeBodies);
  const scoreByDirection: Record<ProcessViewDirectionKey, number> = {
    "positive-z": stage1Scores.positiveZ,
    "negative-z": stage1Scores.negativeZ,
    "positive-x": stage1Scores.positiveX,
    "negative-x": stage1Scores.negativeX,
    "positive-y": stage1Scores.positiveY,
    "negative-y": stage1Scores.negativeY,
  };
  const scoreFieldByDirection: Record<ProcessViewDirectionKey, keyof ProcessViewDirectionScores> = {
    "positive-z": "positiveZ",
    "negative-z": "negativeZ",
    "positive-x": "positiveX",
    "negative-x": "negativeX",
    "positive-y": "positiveY",
    "negative-y": "negativeY",
  };
  const protectedBodies = uniqueTargets.flatMap((target) =>
    [target.body, target.proxy_body].filter((body): body is string => Boolean(body)),
  );
  const cutawayEligibility = {
    bodyNames: new Set(bodyNames),
    highlightBodies: new Set([...view.highlight, ...(view.proxy_bodies ?? []), ...protectedBodies]),
    envelopeBodies,
  };
  const blockedTargetCount = (samples: ProcessViewPickSample[], candidateBodies: string[]) => {
    const bodiesToCount = new Set(candidateBodies);
    return new Set(samples
      .filter((sample) =>
        typeof sample.hit?.body === "string" &&
        bodiesToCount.has(sample.hit.body) &&
        isProcessViewSampleOccluded(sample),
      )
      .map((sample) => processViewTargetKey(sample.target, sample.targetId))).size;
  };
  const candidates = PROCESS_VIEW_AXES.map(({ direction }, order) => {
    const samples = stage1SamplesByDirection[direction];
    const peelable = collectProcessViewCutawayBodies(samples, cutawayEligibility).slice(0, 4);
    const blockedTargets = blockedTargetCount(samples, peelable);
    const unresolvedBodyTargets = new Set(samples
      .filter((sample) =>
        sample.target.kind === "body" &&
        !finalVisibleByDirection[direction].has(processViewTargetKey(sample.target, sample.targetId)),
      )
      .map((sample) => processViewTargetKey(sample.target, sample.targetId)));
    return { direction, order, peelable, blockedTargets, unresolvedBodyTargets };
  })
    .filter(({ peelable, unresolvedBodyTargets }) => peelable.length > 0 || unresolvedBodyTargets.size > 0)
    .sort((a, b) =>
      scoreByDirection[b.direction] - scoreByDirection[a.direction] ||
      b.blockedTargets - a.blockedTargets ||
      a.order - b.order,
    )
    .slice(0, 2);
  const cutawayByDirection: Partial<Record<ProcessViewDirectionKey, string[]>> = {
    "positive-z": [], "negative-z": [], "positive-x": [],
    "negative-x": [], "positive-y": [], "negative-y": [],
  };
  for (const candidate of candidates) {
    const { direction, order } = candidate;
    const axis = PROCESS_VIEW_AXES[order]!;
    const visibleAfterStage1 = finalVisibleByDirection[direction];
    const stage2Probes: ProbeRay[] = uniqueTargets.flatMap((target, targetId) =>
      visibleAfterStage1.has(`target:${targetId}`)
        ? []
        : [{ target: { ...target, point: target.point }, targetId, samplePoint: target.point }],
    );
    let remainingCornerRays = Math.max(0, MAX_VIEW_PICK_RAYS - stage2Probes.length);
    for (const probe of [...stage2Probes]) {
      if (probe.target.kind !== "body") continue;
      for (const samplePoint of (probe.target.samples ?? []).slice(1)) {
        if (remainingCornerRays === 0) break;
        stage2Probes.push({
          ...probe,
          target: { ...probe.target, point: samplePoint },
          samplePoint,
        });
        remainingCornerRays -= 1;
      }
      if (remainingCornerRays === 0) break;
    }
    let cutaway = [...candidate.peelable];
    cutawayByDirection[direction] = cutaway;
    const firstStage2Pick = await runPick(stage2Probes, [axis], cutaway);
    const firstStage2Samples = toPickedSamples(stage2Probes, [axis], firstStage2Pick, 0);
    diagnosticSamplesByDirection[direction].push(...firstStage2Samples);
    let stage2Visible = visibleProcessViewTargets(firstStage2Samples, cutaway.length > 0);
    for (const targetKey of stage2Visible) finalVisibleByDirection[direction].add(targetKey);
    const unresolvedSamples = firstStage2Samples.filter((sample) =>
      !stage2Visible.has(processViewTargetKey(sample.target, sample.targetId)),
    );
    const secondRoundBodies = collectProcessViewCutawayBodies(unresolvedSamples, cutawayEligibility)
      .filter((body) => !cutaway.includes(body));
    const secondRoundTargetCount = blockedTargetCount(unresolvedSamples, secondRoundBodies);
    if (secondRoundTargetCount >= 2 && cutaway.length < 4) {
      const additionalBodies = secondRoundBodies.slice(0, 4 - cutaway.length);
      if (additionalBodies.length) {
        cutaway = [...cutaway, ...additionalBodies];
        cutawayByDirection[direction] = cutaway;
        const secondStage2Pick = await runPick(stage2Probes, [axis], cutaway);
        const secondStage2Samples = toPickedSamples(stage2Probes, [axis], secondStage2Pick, 0);
        diagnosticSamplesByDirection[direction].push(...secondStage2Samples);
        stage2Visible = visibleProcessViewTargets(secondStage2Samples, cutaway.length > 0);
        for (const targetKey of stage2Visible) finalVisibleByDirection[direction].add(targetKey);
      }
    }
  }
  const scores = { ...stage1Scores };
  const firstHits: ProcessViewDirectionMeasurement["firstHits"] = {
    "positive-z": [], "negative-z": [], "positive-x": [],
    "negative-x": [], "positive-y": [], "negative-y": [],
  };
  for (const { direction } of PROCESS_VIEW_AXES) {
    scores[scoreFieldByDirection[direction]] = finalVisibleByDirection[direction].size;
    firstHits[direction] = toFirstHits(diagnosticSamplesByDirection[direction]);
  }
  return { scores, firstHits, cutawayByDirection };
}

function calloutLabel(bomName: string, suffix = "", prefix = ""): string {
  const name = Array.from(bomName.trim());
  const prefixLength = Array.from(prefix).length;
  const suffixLength = Array.from(suffix).length;
  const maxNameLength = MAX_CALLOUT_LABEL_CODEPOINTS - prefixLength - suffixLength;
  if (maxNameLength < 2) return `${prefix}${suffix}`;
  if (name.length <= maxNameLength) return `${prefix}${name.join("")}${suffix}`;
  return `${prefix}${name.slice(0, maxNameLength - 1).join("")}…${suffix}`;
}

function processOnlyCalloutBaseName(bomName: string): string {
  return bomName.split("\\", 1)[0]!.trim();
}

export type CalloutAnchor = { label: string; anchor: [number, number] };
type SolverCallout = CalloutAnchor & {
  member_anchors_px?: [number, number][];
  index: number;
  slotIndex: number;
  box_rect_px: Rect;
};

function calloutGutters(width: number, height: number): { gutterW: number; gutterH: number } {
  return {
    gutterW: Math.max(120, width * CALLOUT_GUTTER_RATIO),
    gutterH: Math.max(72, height * CALLOUT_GUTTER_RATIO),
  };
}

export function calloutSegmentAnchorPenalty(
  origin: [number, number],
  target: [number, number],
  anchors: readonly [number, number][],
): number {
  const dx = target[0] - origin[0];
  const dy = target[1] - origin[1];
  const lengthSquared = dx * dx + dy * dy;
  for (const anchor of anchors) {
    if (anchor[0] === origin[0] && anchor[1] === origin[1]) continue;
    const projection = lengthSquared === 0
      ? 0
      : Math.min(1, Math.max(0, ((anchor[0] - origin[0]) * dx + (anchor[1] - origin[1]) * dy) / lengthSquared));
    const nearestX = origin[0] + projection * dx;
    const nearestY = origin[1] + projection * dy;
    if (Math.hypot(anchor[0] - nearestX, anchor[1] - nearestY) <= 0.5) return 1e6;
  }
  return 0;
}

/** Anchors must lie inside the gutter-inset rectangle for the requested image size. */
export function solveFourQuadrantCallouts(
  size: [number, number],
  anchors: CalloutAnchor[],
): CalloutPlacementDto[] {
  if (anchors.length === 0) return [];
  const [width, height] = size;
  const { gutterW, gutterH } = calloutGutters(width, height);
  const boxW = Math.min(Math.max(110, gutterW - 16), gutterW - 8);
  const boxH = 34;
  const gap = 12;
  const yLo = gutterH + boxH * 0.5 + 4;
  const yHi = height - gutterH - boxH * 0.5 - 4;
  const xLo = gutterW + boxW * 0.5 + 6;
  const xHi = width - gutterW - boxW * 0.5 - 6;
  const slots: Rect[] = [];
  const sideSlotCount = Math.max(0, Math.floor((yHi - yLo) / (boxH + gap)) + 1);
  const topSlotCount = Math.max(0, Math.floor((xHi - xLo) / (boxW + gap)) + 1);
  for (const x1 of [8, width - 8 - boxW]) {
    for (let index = 0; index < sideSlotCount; index += 1) {
      const y = yLo + index * (boxH + gap);
      slots.push([x1, y - boxH * 0.5, x1 + boxW, y + boxH * 0.5]);
    }
  }
  for (const y1 of [8, height - 8 - boxH]) {
    for (let index = 0; index < topSlotCount; index += 1) {
      const x = xLo + index * (boxW + gap);
      slots.push([x - boxW * 0.5, y1, x + boxW * 0.5, y1 + boxH]);
    }
  }
  if (slots.length < anchors.length) {
    throw new Error(`Four-quadrant callout solver has ${slots.length} slots for ${anchors.length} callouts`);
  }
  const distanceToRect = (point: [number, number], rect: Rect): number => {
    const dx = Math.max(rect[0] - point[0], 0, point[0] - rect[2]);
    const dy = Math.max(rect[1] - point[1], 0, point[1] - rect[3]);
    return Math.hypot(dx, dy);
  };
  const anchorPositions = anchors.map(({ anchor }) => anchor);
  const costMatrix = anchors.map(({ anchor }) =>
    slots.map((slot, slotIndex) => {
      const target: [number, number] = [
        Math.min(Math.max(anchor[0], slot[0]), slot[2]),
        Math.min(Math.max(anchor[1], slot[1]), slot[3]),
      ];
      return distanceToRect(anchor, slot) +
        calloutSegmentAnchorPenalty(anchor, target, anchorPositions) +
        1e-9 * slotIndex;
    }),
  );
  const assignments = munkres(costMatrix);
  if (assignments.length !== anchors.length) {
    throw new Error(`Four-quadrant callout solver assigned ${assignments.length} of ${anchors.length} callouts`);
  }
  const slotForAnchor: Array<number | undefined> = Array(anchors.length).fill(undefined);
  const assignedSlots = new Set<number>();
  for (const [anchorIndex, slotIndex] of assignments) {
    if (
      anchorIndex < 0 || anchorIndex >= anchors.length ||
      slotIndex < 0 || slotIndex >= slots.length ||
      slotForAnchor[anchorIndex] !== undefined || assignedSlots.has(slotIndex)
    ) {
      throw new Error("Four-quadrant callout solver returned an invalid slot assignment");
    }
    slotForAnchor[anchorIndex] = slotIndex;
    assignedSlots.add(slotIndex);
  }
  if (slotForAnchor.some((slotIndex) => slotIndex === undefined)) {
    throw new Error("Four-quadrant callout solver left a callout unassigned");
  }
  const placed: SolverCallout[] = anchors.map((anchor, index) => {
    const slotIndex = slotForAnchor[index]!;
    return { ...anchor, index, slotIndex, box_rect_px: slots[slotIndex]! };
  });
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
  const swapSlots = (a: SolverCallout, b: SolverCallout) => {
    [a.slotIndex, b.slotIndex] = [b.slotIndex, a.slotIndex];
    a.box_rect_px = slots[a.slotIndex]!;
    b.box_rect_px = slots[b.slotIndex]!;
  };
  const crossingCount = () => {
    let count = 0;
    for (let i = 0; i < placed.length; i += 1) {
      for (let j = i + 1; j < placed.length; j += 1) {
        if (intersects(placed[i]!, placed[j]!)) count += 1;
      }
    }
    return count;
  };
  let currentCrossings = crossingCount();
  for (let iteration = 0; iteration < anchors.length * anchors.length && currentCrossings > 0; iteration += 1) {
    let bestSwap: { a: SolverCallout; b: SolverCallout; crossings: number; costDelta: number } | undefined;
    for (let i = 0; i < placed.length; i += 1) {
      for (let j = i + 1; j < placed.length; j += 1) {
        const a = placed[i]!;
        const b = placed[j]!;
        if (!intersects(a, b)) continue;
        const currentCost = costMatrix[a.index]![a.slotIndex]! + costMatrix[b.index]![b.slotIndex]!;
        const swappedCost = costMatrix[a.index]![b.slotIndex]! + costMatrix[b.index]![a.slotIndex]!;
        const costDelta = swappedCost - currentCost;
        swapSlots(a, b);
        const crossings = crossingCount();
        swapSlots(a, b);
        if (
          crossings < currentCrossings &&
          (!bestSwap || crossings < bestSwap.crossings ||
            (crossings === bestSwap.crossings && costDelta < bestSwap.costDelta))
        ) {
          bestSwap = { a, b, crossings, costDelta };
        }
      }
    }
    if (!bestSwap) break;
    swapSlots(bestSwap.a, bestSwap.b);
    currentCrossings = bestSwap.crossings;
  }
  const result = placed.map(({ label, anchor, member_anchors_px, box_rect_px }, index) => ({
    id: `callout_${index + 1}`,
    label,
    anchor_px: anchor,
    ...(member_anchors_px?.length ? { member_anchors_px } : {}),
    box_rect_px,
    visible: true,
  }));
  const crossings = countSegmentCrossings(result);
  if (crossings > 0) {
    throw new Error(`Four-quadrant callout solver left ${crossings} leader-line crossing(s)`);
  }
  let boxOverlaps = 0;
  for (let i = 0; i < result.length; i += 1) {
    for (let j = i + 1; j < result.length; j += 1) {
      const a = result[i]!.box_rect_px;
      const b = result[j]!.box_rect_px;
      if (a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]) boxOverlaps += 1;
    }
  }
  if (boxOverlaps > 0) {
    throw new Error(`Four-quadrant callout solver left ${boxOverlaps} overlapping callout box(es)`);
  }
  return result;
}

/// 按工序类型选择相机；工位高亮可由实体或合成锚点驱动。
export function planOperationView(
  bodies: EvalBody[],
  slice: Pick<OperationSliceDto, "active_parts" | "historical_occurrences">,
  [width, height]: [number, number],
  highlightParts?: HighlightPart[],
  processDirection?: ProcessViewDirection,
  includeCallouts = true,
  envelopeOccurrences?: ReadonlySet<string>,
  cutawayBodies: string[] = [],
): OperationView {
  const processOnly = slice.active_parts.length === 0;
  const { gutterW, gutterH } = calloutGutters(width, height);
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
        label: calloutLabel(processOnlyCalloutBaseName(part.bom_name)),
      }));
  const boxes = new Map<string, { min: Vec3; max: Vec3 }>();
  for (const body of bodies) {
    if (body.bbox) boxes.set(body.name, body.bbox);
  }
  if (processOnly && plannedParts.length > 0 && processDirection === undefined) {
    throw new Error("Process-only highlight views require a geometry-selected camera direction");
  }
  const processAngles = processOnly && processDirection ? processViewAngles(processDirection) : undefined;
  const yaw = processAngles?.yaw ?? (processOnly ? 0 : ISO_YAW);
  const viewPitch = processAngles?.pitch ?? (processOnly ? Math.PI / 2 : ISO_PITCH);
  const { forward, right, up } = basis(yaw, viewPitch);
  const partBodies = plannedParts.map((part) => [...new Set(part.occurrences.filter((name) => boxes.has(name)))]);
  const anchor_proxies = processOnly && envelopeOccurrences
    ? resolveSupportingBodyProxies(bodies, slice.historical_occurrences, highlightParts ?? [], envelopeOccurrences)
    : [];
  const proxy_bodies = [...new Set(anchor_proxies.map(({ body }) => body))];
  const highlight = [...new Set([...partBodies.flat(), ...proxy_bodies])];
  const lit = new Set(highlight);
  const cutawaySet = new Set(cutawayBodies);
  const context = [...new Set(slice.historical_occurrences.filter((name) =>
    boxes.has(name) && !lit.has(name) && !cutawaySet.has(name),
  ))];
  const bodyTargets = highlight.map((name) => center(boxes.get(name)!));
  const anchorTargets = processOnly ? plannedParts.flatMap((part) => part.anchors_mm) : [];
  const hasTargets = bodyTargets.length > 0 || anchorTargets.length > 0;

  const allBodyPoints = [...boxes.values()].flatMap(corners);
  const visibleBodyPoints = [...new Set([...highlight, ...context])]
    .flatMap((name) => boxes.has(name) ? corners(boxes.get(name)!) : []);
  const framePoints = processOnly && hasTargets && visibleBodyPoints.length ? visibleBodyPoints : allBodyPoints;
  const whole = screenExtent(framePoints, right, up);
  const focusPoints = hasTargets
    ? [...highlight.flatMap((name) => corners(boxes.get(name)!)), ...anchorTargets]
    : allBodyPoints;
  const focus = screenExtent(focusPoints, right, up);
  const region: Rect = processOnly && hasTargets && includeCallouts
    ? [gutterW + 12, gutterH + 12, width - gutterW - 12, height - gutterH - 12]
    : hasTargets
      ? [MODEL_LEFT, MARGIN, width - MARGIN, height - MARGIN]
      : [MARGIN, MARGIN, width - MARGIN, height - MARGIN];
  const regionW = region[2] - region[0];
  const regionH = region[3] - region[1];
  const fit = (e: typeof whole) => Math.min(regionW / Math.max(e.rMax - e.rMin, 1e-6), regionH / Math.max(e.uMax - e.uMin, 1e-6));
  const scale = processOnly && hasTargets
    ? Math.min(fit(focus), fit(whole) * PROCESS_CONTEXT_FIT)
    : Math.min(fit(focus), fit(whole) / MIN_CONTEXT);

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

  const anchors: Array<{
    label: string;
    anchor: [number, number];
    member_anchors_px?: [number, number][];
    count: number;
    radius: number;
    partCounts: Map<number, number>;
  }> = [];
  if (processOnly) {
    plannedParts.forEach((part, partIndex) => {
      const radius = partBodies[partIndex]!.length
        ? CALLOUT_CLUSTER_RADIUS_PX
        : ANCHOR_ONLY_CALLOUT_CLUSTER_RADIUS_PX;
      const points = [
        ...partBodies[partIndex]!.map((name) => center(boxes.get(name)!)),
        ...part.anchors_mm,
      ];
      for (const point of points) {
        const projected = project(point);
        const cluster = anchors.find((item) =>
          Math.hypot(item.anchor[0] - projected[0], item.anchor[1] - projected[1]) < Math.min(item.radius, radius),
        );
        if (cluster) {
          const count = cluster.count + 1;
          cluster.anchor = [
            (cluster.anchor[0] * cluster.count + projected[0]) / count,
            (cluster.anchor[1] * cluster.count + projected[1]) / count,
          ];
          (cluster.member_anchors_px ??= []).push(projected);
          cluster.count = count;
          cluster.radius = Math.min(cluster.radius, radius);
          cluster.partCounts.set(partIndex, (cluster.partCounts.get(partIndex) ?? 0) + 1);
        } else {
          anchors.push({
            label: part.label,
            anchor: projected,
            member_anchors_px: [projected],
            count: 1,
            radius,
            partCounts: new Map([[partIndex, 1]]),
          });
        }
      }
    });
    anchors.splice(0, anchors.length, ...mergeProcessCalloutClusters(anchors));
    anchors.sort((a, b) => a.anchor[1] - b.anchor[1] || a.anchor[0] - b.anchor[0]);
    anchors.splice(
      0,
      anchors.length,
      ...selectProcessCalloutClusters(anchors, plannedParts.length, MAX_PROCESS_CALLOUTS),
    );
    anchors.sort((a, b) => a.anchor[1] - b.anchor[1] || a.anchor[0] - b.anchor[0]);
    anchors.forEach((item, index) => {
      const partCounts = [...(item.partCounts ?? [])].sort((a, b) => b[1] - a[1] || a[0] - b[0]);
      const baseNames = partCounts.map(([partIndex]) =>
        processOnlyCalloutBaseName(plannedParts[partIndex]!.bom_name),
      );
      const firstName = baseNames[0]!;
      const sameBaseName = baseNames.every((name) => name === firstName);
      const suffix = partCounts.length > 1 && !sameBaseName
        ? `等\u00d7${item.count}`
        : item.count > 1 ? `\u00d7${item.count}` : "";
      item.label = calloutLabel(firstName, suffix, `${index + 1} `);
      item.anchor = [Math.round(item.anchor[0]), Math.round(item.anchor[1])];
      if (item.count > 1) {
        item.member_anchors_px = (item.member_anchors_px ?? []).map(([x, y]) => [Math.round(x), Math.round(y)]);
      } else delete item.member_anchors_px;
    });
  } else {
    plannedParts.forEach((part, idx) => {
      const first = partBodies[idx]![0];
      if (!first || anchors.length >= MAX_CALLOUTS) return;
      const [x, y] = project(center(boxes.get(first)!));
      if (anchors.some((a) => Math.hypot(a.anchor[0] - x, a.anchor[1] - y) < 6)) return;
      anchors.push({
        label: part.label,
        anchor: [Math.round(x), Math.round(y)],
        count: 1,
        radius: CALLOUT_CLUSTER_RADIUS_PX,
        partCounts: new Map([[idx, 1]]),
      });
    });
    anchors.sort((a, b) => a.anchor[1] - b.anchor[1]);
  }
  const callouts: CalloutPlacementDto[] = !includeCallouts
    ? []
    : processOnly
      ? anchors.length > 0 ? solveFourQuadrantCallouts([width, height], anchors) : []
      : layoutActivePartCallouts(height, anchors);

  const active_bboxes_px: Rect[] = [];
  if (highlight.length && !processOnly) {
    const [x0, y0] = project(add(add([0, 0, 0], right, focus.rMin), up, focus.uMax));
    const [x1, y1] = project(add(add([0, 0, 0], right, focus.rMax), up, focus.uMin));
    active_bboxes_px.push([Math.floor(x0), Math.floor(y0), Math.ceil(x1), Math.ceil(y1)]);
  }
  return {
    camera,
    process_only: processOnly,
    highlight,
    proxy_bodies,
    anchor_proxies,
    cutaway: [...cutawaySet],
    context,
    callouts,
    active_bboxes_px,
  };
}

export function operationViewCommands(view: OperationView, bodyNames: string[]): Array<Record<string, unknown>> {
  const cutaway = [...new Set(view.cutaway ?? [])];
  const cutawayNames = new Set(cutaway);
  const shown = new Set([...view.highlight, ...view.context]);
  const hidden = [...new Set([...bodyNames.filter((name) => !shown.has(name)), ...cutaway])];
  const context = view.context.filter((name) => !cutawayNames.has(name));
  return [
    ...(hidden.length ? [{ command: "browser.visibility", params: { items: hidden, visible: false } }] : []),
    ...(context.length
      ? [{
          command: "appearance.assign",
          params: {
            bodies: context,
            color: view.process_only ? "#c9ced6" : "#b8c0ca",
            opacity: view.process_only ? 0.35 : 0.3,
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
    const fileCode = createHash("sha256").update(opCode).update(JSON.stringify(view)).digest("hex").slice(0, 16);
    const outPng = path.join(outDir, `${fileCode}.png`);
    const render = acquireRenderSlot()
      .then(() => renderOperationView(solidcraftBin, stpPath, bodyNames, view, size, outPng))
      .then(() => outPng)
      .finally(releaseRenderSlot);
    renders.set(opCode, render);
  }
  return renders;
}
