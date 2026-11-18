import type { OperationSliceDto } from "./guardrails";

export interface OrthoCameraSpec {
  target: [number, number, number];
  yaw: number;
  pitch: number;
  distance: number;
  fov: 0;
}

export interface VlmPoseVerdict {
  invertedSubassembly: boolean;
  clampOcclusion: boolean;
  suggestedYawDeltaRad?: number;
}

export interface PoseLoopInput {
  slice: OperationSliceDto;
  cylinderNormals: Array<[number, number, number]>;
  regionSpanMm: number;
  locatingPinVectorMm?: [number, number, number];
  executeCommand: (cmd: string, args: Record<string, unknown>) => Promise<unknown>;
  evaluateVisibility: (camera: OrthoCameraSpec) => Promise<number>;
  vlmInspect: (turn: number, camera: OrthoCameraSpec) => Promise<VlmPoseVerdict>;
}

export interface PoseLoopResult {
  camera: OrthoCameraSpec;
  visibleAnchorRatio: number;
  flipped180: boolean;
  vlmTurnsUsed: number;
}

function dominantAxisNormal(normals: Array<[number, number, number]>): [number, number, number] {
  if (normals.length === 0) {
    return [0, -1, 0];
  }
  let sx = 0;
  let sy = 0;
  let sz = 0;
  for (const [nx, ny, nz] of normals) {
    sx += nx;
    sy += ny;
    sz += nz;
  }
  const len = Math.hypot(sx, sy, sz);
  if (len <= 1e-9) {
    return [0, -1, 0];
  }
  return [sx / len, sy / len, sz / len];
}

export function cameraFromHoleNormal(
  normal: [number, number, number],
  regionSpanMm: number,
): OrthoCameraSpec {
  // Camera looks along -normal (eye is in direction +normal from target)
  const [nx, ny, nz] = normal;
  const horiz = Math.hypot(nx, ny);
  const pitch = Math.max(-Math.PI / 2 + 0.05, Math.min(Math.PI / 2 - 0.05, Math.atan2(nz, horiz || 1e-6)));
  const yaw = horiz > 1e-6 ? Math.atan2(-nx, -ny) : -Math.PI / 4;
  const distance = Math.max(50, 1.45 * Math.max(regionSpanMm, 20));
  return {
    target: [0, 0, 0],
    yaw,
    pitch: Math.abs(pitch) > 1.3 ? 0.55 : pitch,
    distance,
    fov: 0,
  };
}

/**
 * Implements the 3-stage `sop-pose-and-jig` orientation & occlusion loop (max 2 VLM turns).
 */
export async function runPoseAndJigLoop(input: PoseLoopInput): Promise<PoseLoopResult> {
  let flipped180 = false;

  // Stage 1: Deterministic upright check + orthographic camera facing -n
  if (input.locatingPinVectorMm && input.locatingPinVectorMm[2] > 0.25) {
    const activeBodies = input.slice.active_parts.flatMap((p) =>
      p.occurrences.filter((o) => !o.startsWith("virtual://")),
    );
    await input.executeCommand("solid.move", {
      bodies: [...input.slice.historical_occurrences, ...activeBodies],
      axis: [1, 0, 0],
      angle: 180,
    });
    flipped180 = true;
  }

  const n = dominantAxisNormal(input.cylinderNormals);
  let bestCam = cameraFromHoleNormal(n, input.regionSpanMm);

  // Stage 2: Exact B-Rep ray occlusion precheck; sample ±35° cone if >20% anchors occluded
  let bestVis = await input.evaluateVisibility(bestCam);
  if (bestVis < 0.8) {
    const coneRad = (35 * Math.PI) / 180;
    const offsets: Array<[number, number]> = [
      [-coneRad, 0.35],
      [coneRad, 0.35],
      [0, coneRad],
      [-coneRad * 0.5, coneRad * 0.8],
      [coneRad * 0.5, coneRad * 0.8],
    ];
    for (const [dyaw, dpitch] of offsets) {
      const candidateCam: OrthoCameraSpec = {
        ...bestCam,
        yaw: bestCam.yaw + dyaw,
        pitch: Math.max(-1.45, Math.min(1.45, bestCam.pitch + dpitch)),
      };
      const vis = await input.evaluateVisibility(candidateCam);
      if (vis > bestVis) {
        bestVis = vis;
        bestCam = candidateCam;
      }
    }
  }

  // Stage 3: Multimodal semantic inspection (strictly capped at 2 correction turns)
  let vlmTurnsUsed = 0;
  for (let turn = 1; turn <= 2; turn += 1) {
    vlmTurnsUsed = turn;
    await input.executeCommand("view.apply", { camera: bestCam });
    const verdict = await input.vlmInspect(turn, bestCam);
    if (!verdict.invertedSubassembly && !verdict.clampOcclusion) {
      break;
    }
    if (verdict.invertedSubassembly && !flipped180) {
      const activeBodies = input.slice.active_parts.flatMap((p) =>
        p.occurrences.filter((o) => !o.startsWith("virtual://")),
      );
      await input.executeCommand("solid.move", {
        bodies: [...input.slice.historical_occurrences, ...activeBodies],
        axis: [1, 0, 0],
        angle: 180,
      });
      flipped180 = true;
    }
    if (verdict.clampOcclusion) {
      bestCam = {
        ...bestCam,
        yaw: bestCam.yaw + (verdict.suggestedYawDeltaRad ?? 0.45),
      };
      bestVis = await input.evaluateVisibility(bestCam);
    }
  }

  return {
    camera: bestCam,
    visibleAnchorRatio: bestVis,
    flipped180,
    vlmTurnsUsed,
  };
}
