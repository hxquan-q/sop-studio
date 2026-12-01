import { describe, expect, it } from "vitest";
import type { AgentSessionEvent } from "@earendil-works/pi-coding-agent";
import type { OperationSliceDto } from "../src/guardrails";
import { buildAuthorPrompt, promptNonEmpty } from "../src/step_agent";
import { assistantEventError, extractJsonObject } from "../src/routing_parser";

describe("empty and fenced Agent replies", () => {
  it("retries a thinking-only completion and extracts fenced JSON with surrounding prose", async () => {
    let attempts = 0;
    const reply = await promptNonEmpty(async () => {
      attempts += 1;
      return attempts === 1 ? "" : '```json\n{"part_codes":["P1"],"reason":"定位"}\n```';
    });
    expect(attempts).toBe(2);
    expect(extractJsonObject(reply)).toEqual({ part_codes: ["P1"], reason: "定位" });
  });

  it("surfaces an errored empty Pi message instead of treating it as JSON", () => {
    const error = assistantEventError({
      type: "message_end",
      message: {
        role: "assistant",
        stopReason: "error",
        errorMessage: '402: {"message":"Mistral API rejected the request","type":"invalid_request_error"}',
      },
    } as unknown as AgentSessionEvent);
    expect(error).toContain("402");
    expect(error).toContain("Mistral API rejected the request");
  });

  it("does not retry a provider error as an empty reply", async () => {
    const error = assistantEventError({
      type: "message_end",
      message: { role: "assistant", stopReason: "error", errorMessage: "402: budget exhausted" },
    } as unknown as AgentSessionEvent);
    let attempts = 0;
    await expect(
      promptNonEmpty(async () => {
        attempts += 1;
        throw new Error(`Pi assistant error: ${error}`);
      }),
    ).rejects.toThrow("402: budget exhausted");
    expect(attempts).toBe(1);
  });
});

describe("buildAuthorPrompt", () => {
  it("uses station quantities in the material context and falls back to BOM shares", () => {
    const slice: OperationSliceDto = {
      op_code: "A10-1",
      sheet_name: "A10-1 装配",
      is_critical_star: false,
      channel: "cad_3d",
      jig_codes: [],
      active_parts: [
        {
          part_code: "P1",
          bom_name: "螺钉",
          step_product_name: null,
          material_tier: "exact",
          bom_qty: 9.5,
          station_qty: 2,
          unit: "PCS",
          occurrences: [],
          synthesized_anchors_mm: [],
        },
        {
          part_code: "P2",
          bom_name: "垫片",
          step_product_name: null,
          material_tier: "exact",
          bom_qty: 9.5,
          station_qty: null,
          unit: "PCS",
          occurrences: [],
          synthesized_anchors_mm: [],
        },
      ],
      historical_occurrences: [],
      authorized_constraints: [],
      allowed_warnings: [],
      ambiguity_flag: false,
      quality_flags: [],
      slice_sha256: "slice-hash",
    };
    const prompt = buildAuthorPrompt({ slice, instructions_text: "" }, []);
    const dataLine = prompt.split("\n").find((line) => line.startsWith("工序数据："));
    const payload = JSON.parse(dataLine!.slice("工序数据：".length)) as {
      materials: Array<{ qty: string }>;
    };

    expect(payload.materials.map((part) => part.qty)).toEqual(["2", "9.5"]);
  });
});
