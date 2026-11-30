import fs from "node:fs";
import { z } from "zod";
import type { BomRow } from "./ingest";
import {
  extractJsonArray,
  promptWithCandidates,
  type ResolveModelCandidates,
  type RoutingStep,
} from "./routing_parser";

const SYSTEM_PROMPT =
  "你是装配工艺工程师。根据各工序的名称、作业内容和已用物料，把工艺路线没有引用的 BOM 物料各指派到最合理的一道工序。" +
  "你只输出一个 JSON 数组，不输出解释或代码块标记。";

const TEXT_LIMIT = 200;

export interface UnreferencedMaterial {
  code: string;
  name: string;
  qty: number;
  unit: string;
}

const AssignmentSchema = z.object({
  code: z.coerce.string().trim(),
  op_code: z.coerce.string().trim(),
  reason: z.coerce.string().default(""),
});

export type MaterialAssignment = z.output<typeof AssignmentSchema>;

/// BOM codes (quantities summed per code) that no routing step lists in its materials.
export function unreferencedMaterials(bomRows: BomRow[], steps: RoutingStep[]): UnreferencedMaterial[] {
  const referenced = new Set(steps.flatMap((s) => s.materials.map((m) => m.code.trim())));
  const byCode = new Map<string, UnreferencedMaterial>();
  for (const row of bomRows) {
    const code = row.part_code.trim();
    if (referenced.has(code)) continue;
    const prev = byCode.get(code);
    byCode.set(code, { code, name: row.bom_name, unit: row.unit, qty: (prev?.qty ?? 0) + row.qty });
  }
  return [...byCode.values()];
}

function assignPrompt(materials: UnreferencedMaterial[], steps: RoutingStep[]): string {
  const clip = (parts: string[]) => parts.join("；").replace(/\s+/g, " ").slice(0, TEXT_LIMIT);
  const ops = steps.map((s) =>
    [s.op_code, s.op_name, clip(s.steps), clip(s.materials.map((m) => m.name))].join("\t"),
  );
  const mats = materials.map((m) => [m.code, m.name, `${m.qty} ${m.unit}`].join("\t"));
  return (
    `工序（工序号\t工序名称\t作业内容\t已用物料）：\n${ops.join("\n")}\n\n` +
    `待指派物料（物料编码\t物料名称\t数量）：\n${mats.join("\n")}\n\n` +
    "每个待指派物料输出一个对象：{code 物料编码, op_code 工序号, reason 一句话依据}。" +
    "按该物料在哪道工序被预处理、预制、装配或包装来判断：腔体/盖板等结构件归对应的预处理或预制工序，" +
    "电子元器件归装配其所属部件的工序，标签和包材归包装工序。op_code 必须取自上面的工序号，每个物料只指派一道工序。"
  );
}

/// Model output is untrusted: suggestions naming an unknown material or operation, or repeating a
/// material, are dropped, and those materials stay unassigned for the engineer to place by hand.
export async function suggestMaterialOps(
  materials: UnreferencedMaterial[],
  steps: RoutingStep[],
  scratchDir: string,
  resolveCandidates?: ResolveModelCandidates,
): Promise<MaterialAssignment[]> {
  fs.mkdirSync(scratchDir, { recursive: true });
  const parsed = await promptWithCandidates(
    SYSTEM_PROMPT,
    assignPrompt(materials, steps),
    scratchDir,
    resolveCandidates,
    {},
    (reply) => z.array(AssignmentSchema).parse(extractJsonArray(reply)),
  );
  const codes = new Set(materials.map((m) => m.code));
  const ops = new Set(steps.map((s) => s.op_code));
  const seen = new Set<string>();
  return parsed.filter((a) => {
    if (!codes.has(a.code) || !ops.has(a.op_code) || seen.has(a.code)) return false;
    seen.add(a.code);
    return true;
  });
}
