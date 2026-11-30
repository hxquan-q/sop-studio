export interface PartNodeDto {
  part_code: string;
  bom_name: string;
  step_product_name: string | null;
  material_tier: "exact" | "gb_fastener" | "pinyin_semantic" | "virtual_consumable";
  bom_qty: number;
  station_qty?: number | null;
  unit: string;
  occurrences: string[];
  synthesized_anchors_mm: number[][];
}

export interface ConstraintEdgeDto {
  source_id: string;
  target_id: string;
  kind: "mate" | "align" | "insert" | "thread_mate" | "containment";
  axis_mm?: number[] | null;
  torque_spec?: string | null;
  driver_bit?: string | null;
}

export interface OperationSliceDto {
  op_code: string;
  sheet_name: string;
  is_critical_star: boolean;
  channel: "cad_3d" | "hybrid_port_diagram" | "asset_photo_qa";
  jig_codes: string[];
  active_parts: PartNodeDto[];
  historical_occurrences: string[];
  authorized_constraints: ConstraintEdgeDto[];
  allowed_warnings: string[];
  ambiguity_flag: boolean;
  quality_flags: string[];
  slice_sha256: string;
}

export interface CalloutPlacementDto {
  id: string;
  label: string;
  anchor_px: [number, number];
  member_anchors_px?: [number, number][];
  box_rect_px: [number, number, number, number]; // [xMin, yMin, xMax, yMax]
  visible: boolean;
}

export interface CandidateStepOutput {
  instructions_text: string;
  callouts: CalloutPlacementDto[];
  active_bboxes_px: Array<[number, number, number, number]>;
  has_section_cut: boolean;
  vlm_clarity_passed: boolean;
}

export interface SingleGateVerdict {
  passed: boolean;
  reasons: string[];
}

export interface GuardrailScorecard {
  allPassed: boolean;
  gates: {
    G1: SingleGateVerdict;
    G2: SingleGateVerdict;
    G3: SingleGateVerdict;
    G4: SingleGateVerdict;
  };
}

export const BANNED_VAGUE_WORDS = [
  "适量",
  "拧紧即可",
  "大概",
  "视情况",
  "左右",
  "适当",
] as const;

function nearestBoxAttachmentPoint(
  anchor: [number, number],
  rect: [number, number, number, number],
): [number, number] {
  const [xMin, yMin, xMax, yMax] = rect;
  const cx = Math.min(Math.max(anchor[0], xMin), xMax);
  const cy = Math.min(Math.max(anchor[1], yMin), yMax);
  return [cx, cy];
}

function ccw(a: [number, number], b: [number, number], c: [number, number]): number {
  return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
}

function onSegment(a: [number, number], b: [number, number], p: [number, number]): boolean {
  return (
    p[0] >= Math.min(a[0], b[0]) - 1e-6 &&
    p[0] <= Math.max(a[0], b[0]) + 1e-6 &&
    p[1] >= Math.min(a[1], b[1]) - 1e-6 &&
    p[1] <= Math.max(a[1], b[1]) + 1e-6
  );
}

export function segmentsIntersect(
  p1: [number, number],
  p2: [number, number],
  q1: [number, number],
  q2: [number, number],
): boolean {
  const d1 = ccw(p1, p2, q1);
  const d2 = ccw(p1, p2, q2);
  const d3 = ccw(q1, q2, p1);
  const d4 = ccw(q1, q2, p2);

  if (((d1 > 1e-6 && d2 < -1e-6) || (d1 < -1e-6 && d2 > 1e-6)) &&
      ((d3 > 1e-6 && d4 < -1e-6) || (d3 < -1e-6 && d4 > 1e-6))) {
    return true;
  }
  if (Math.abs(d1) <= 1e-6 && onSegment(p1, p2, q1)) return true;
  if (Math.abs(d2) <= 1e-6 && onSegment(p1, p2, q2)) return true;
  if (Math.abs(d3) <= 1e-6 && onSegment(q1, q2, p1)) return true;
  if (Math.abs(d4) <= 1e-6 && onSegment(q1, q2, p2)) return true;
  return false;
}

export function countSegmentCrossings(callouts: CalloutPlacementDto[]): number {
  // Hidden callouts draw no leader line, so they cannot cross one on the sheet —
  // the studio preview counts the same way (countLeaderCrossings).
  const leaders = callouts
    .filter((c) => c.visible)
    .map((c) => ({
    a: c.anchor_px,
    b: nearestBoxAttachmentPoint(c.anchor_px, c.box_rect_px),
  }));
  let crossings = 0;
  for (let i = 0; i < leaders.length; i += 1) {
    for (let j = i + 1; j < leaders.length; j += 1) {
      const li = leaders[i]!;
      const lj = leaders[j]!;
      if (
        Math.abs(li.a[0] - lj.a[0]) <= 1e-6 &&
        Math.abs(li.a[1] - lj.a[1]) <= 1e-6
      ) {
        continue;
      }
      if (segmentsIntersect(li.a, li.b, lj.a, lj.b)) {
        crossings += 1;
      }
    }
  }
  return crossings;
}

function rectsOverlap(
  a: [number, number, number, number],
  b: [number, number, number, number],
): boolean {
  return a[0] < b[2] - 1e-6 && a[2] > b[0] + 1e-6 && a[1] < b[3] - 1e-6 && a[3] > b[1] + 1e-6;
}

export function formatBomQty(qty: number): string {
  return Number.isInteger(qty) ? String(qty) : String(Number(qty.toFixed(4)));
}

/// SOP 原文写法各异（430℃±20℃、3-5S、2×43 dBm），比对受控工艺值前统一温度单位、连字符、空白和大小写。
function normalizeSpec(value: string): string {
  return value
    .replace(/[℃°]C?/gi, "")
    .replace(/[–—−－~～]/g, "-")
    .replace(/\s+/g, "")
    .toLowerCase();
}

export class SOPStepPostGuardrail {
  /// `processParams` 是作业步骤以外可写受控工艺值的位置：本页工艺参数栏，以及续页所属前页的步骤与参数。
  evaluate(
    slice: OperationSliceDto,
    candidate: CandidateStepOutput,
    processParams: readonly string[] = [],
  ): GuardrailScorecard {
    const text = candidate.instructions_text || "";

    // G1: Material & Quantity Conservation
    const g1Reasons: string[] = [];
    for (const part of slice.active_parts) {
      const hasIdentity = text.includes(part.part_code) || text.includes(part.bom_name);
      if (!hasIdentity) {
        g1Reasons.push(`Missing active part '${part.bom_name}' (${part.part_code})`);
      }
      const qtyStr = formatBomQty(part.station_qty ?? part.bom_qty);
      const qtyRegex = new RegExp(`(?<!\\d)${qtyStr.replace(".", "\\.")}(?!\\d)`);
      if (!qtyRegex.test(text)) {
        g1Reasons.push(
          `Missing exact station quantity '${qtyStr}' for part '${part.part_code}'`,
        );
      }
    }

    // G2: Controlled RF Process Dictionary & Zero Vague Words
    const g2Reasons: string[] = [];
    for (const badWord of BANNED_VAGUE_WORDS) {
      if (text.includes(badWord)) {
        g2Reasons.push(`Forbidden vague process word '${badWord}' detected`);
      }
    }
    for (const constraint of slice.authorized_constraints) {
      if (constraint.torque_spec && !text.includes(constraint.torque_spec)) {
        g2Reasons.push(
          `Missing authorized torque specification '${constraint.torque_spec}'`,
        );
      }
      if (constraint.driver_bit && !text.includes(constraint.driver_bit)) {
        g2Reasons.push(`Missing authorized driver bit '${constraint.driver_bit}'`);
      }
    }
    const combinedLabel = `${slice.sheet_name} ${text}`;
    const spec = normalizeSpec([text, ...processParams].join("\n"));
    // 物料名里的“焊接”（如“镀铜焊接 调试辅料”）不代表本工步要焊接；只用钎焊机的工步按档位控温，不适用烙铁 430±20 ℃。
    const processLabel = slice.active_parts.reduce(
      (label, part) => label.split(part.bom_name).join(""),
      combinedLabel,
    );
    const ironSoldering = processLabel.includes("烙铁") ||
      (processLabel.includes("焊接") && !/钎焊|钳焊/.test(processLabel));
    if (ironSoldering &&
        (!spec.includes("430±20") || !spec.includes("3-5s"))) {
      g2Reasons.push("Soldering step must specify controlled '430±20 ℃' and '3–5 s'");
    }
    if (combinedLabel.includes("4310") && combinedLabel.includes("法兰") &&
        (!spec.includes("7±0.5") || !spec.includes("26±1"))) {
      g2Reasons.push("4310 flange step must specify two-stage '7±0.5' and '26±1 kgf.cm'");
    }
    if (slice.sheet_name.includes("互调测试") && !spec.includes("43dbm") && !spec.includes("109dbm")) {
      g2Reasons.push("PIM test step must include controlled '2×43 dBm' / '>=109 dBm' threshold");
    }

    // G3: Exact B-Rep Anchor Visibility
    const g3Reasons: string[] = [];
    for (const c of candidate.callouts) {
      if (!c.visible && !candidate.has_section_cut) {
        g3Reasons.push(
          `Callout anchor '${c.id}' is occluded without an active inspect.section cut`,
        );
      }
    }

    // G4: Zero Leader-Line Crossing & Active Part Bounding-Box Non-Overlap + VLM Clarity
    const g4Reasons: string[] = [];
    const crossings = countSegmentCrossings(candidate.callouts);
    if (crossings > 0) {
      g4Reasons.push(`Detected ${crossings} leader-line segment crossing(s) (must be 0)`);
    }
    for (const c of candidate.callouts) {
      for (const activeBox of candidate.active_bboxes_px) {
        if (rectsOverlap(c.box_rect_px, activeBox)) {
          g4Reasons.push(`Callout box '${c.id}' overlaps an active newly-installed part bbox`);
          break;
        }
      }
    }
    if (!candidate.vlm_clarity_passed) {
      g4Reasons.push("VLM clarity judge rejected callout/highlight legibility");
    }

    const G1 = { passed: g1Reasons.length === 0, reasons: g1Reasons };
    const G2 = { passed: g2Reasons.length === 0, reasons: g2Reasons };
    const G3 = { passed: g3Reasons.length === 0, reasons: g3Reasons };
    const G4 = { passed: g4Reasons.length === 0, reasons: g4Reasons };

    return {
      allPassed: G1.passed && G2.passed && G3.passed && G4.passed,
      gates: { G1, G2, G3, G4 },
    };
  }
}
