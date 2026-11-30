import { describe, expect, it } from "vitest";
import { countSegmentCrossings, type PartNodeDto } from "../src/guardrails";
import { operationViewCommands, planOperationView, solveFourQuadrantCallouts } from "../src/op_view";

describe("planOperationView", () => {
  it("lays out twenty scattered anchors with no crossings or box overlaps", () => {
    const coords: Array<[number, number]> = [
      [310, 220], [295, 640], [330, 410], [280, 260], [340, 580],
      [880, 250], [910, 620], [860, 390], [895, 310], [870, 520],
      [520, 195], [680, 205], [440, 210], [610, 190],
      [460, 690], [640, 705], [550, 680], [720, 695], [360, 440], [820, 450],
    ];
    const callouts = solveFourQuadrantCallouts([1200, 900], coords.map((anchor, index) => ({
      label: `part-${index + 1}`,
      anchor,
    })));

    expect(callouts).toHaveLength(20);
    expect(countSegmentCrossings(callouts)).toBe(0);
    for (let i = 0; i < callouts.length; i += 1) {
      for (let j = i + 1; j < callouts.length; j += 1) {
        const a = callouts[i]!.box_rect_px;
        const b = callouts[j]!.box_rect_px;
        expect(a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]).toBe(false);
      }
    }
  });

  it("matches the Python solver's fixed four-quadrant parity slots", () => {
    const callouts = solveFourQuadrantCallouts([1200, 900], [
      { label: "Solder", anchor: [360, 280] },
      { label: "Nut", anchor: [380, 520] },
      { label: "Screw", anchor: [840, 340] },
    ]);

    expect(callouts.map(({ id, box_rect_px }) => [id, box_rect_px])).toEqual([
      ["callout_1", [8, 263, 160.00000000000003, 297]],
      ["callout_2", [8, 503, 160.00000000000003, 537]],
      ["callout_3", [1040, 323, 1192, 357]],
    ]);
  });

  it("uses the station quantity in active-part callout labels", () => {
    const part: PartNodeDto = {
      part_code: "P1",
      bom_name: "螺钉",
      step_product_name: null,
      material_tier: "exact",
      bom_qty: 9.5,
      station_qty: 2,
      unit: "PCS",
      occurrences: ["Screw_1"],
      synthesized_anchors_mm: [],
    };
    const view = planOperationView(
      [{ name: "Screw_1", bbox: { min: [0, 0, 0], max: [10, 10, 10] } }],
      { active_parts: [part], historical_occurrences: [] },
      [800, 600],
    );

    expect(view.callouts[0]?.label).toBe("螺钉×2");
    expect(view.active_bboxes_px).toHaveLength(1);
  });

  it("highlights installed parts at process-only stations without a quantity label", () => {
    const bodies = [
      { name: "Screw_1", bbox: { min: [0, 0, 0] as [number, number, number], max: [10, 10, 10] as [number, number, number] } },
      { name: "Housing", bbox: { min: [20, 0, 0] as [number, number, number], max: [30, 10, 10] as [number, number, number] } },
    ];
    const view = planOperationView(
      bodies,
      { active_parts: [], historical_occurrences: ["Screw_1", "Housing"] },
      [800, 600],
      [{ part_code: "P1", bom_name: "调谐螺杆", occurrences: ["Screw_1"] }],
    );

    expect(view.highlight).toEqual(["Screw_1"]);
    expect(view.context).toEqual(["Housing"]);
    expect(view.active_bboxes_px).toEqual([]);
    expect(view.process_only).toBe(true);
    expect(view.camera.pitch).toBeCloseTo(Math.PI / 2);
    expect(view.callouts).toHaveLength(1);
    expect(view.callouts[0]?.label).toBe("1 调谐螺杆");
    expect(countSegmentCrossings(view.callouts)).toBe(0);
    expect(operationViewCommands(view, ["Screw_1", "Housing", "Future"])).toContainEqual({
      command: "appearance.assign",
      params: { bodies: ["Housing"], color: "#c9ced6", opacity: 1 },
    });
    expect(operationViewCommands(view, ["Screw_1", "Housing", "Future"])).toContainEqual({
      command: "appearance.assign",
      params: { bodies: ["Screw_1"], color: "#e8542c", opacity: 1 },
    });
    expect(operationViewCommands(view, ["Screw_1", "Housing", "Future"])).toContainEqual({
      command: "browser.visibility",
      params: { items: ["Future"], visible: false },
    });
  });

  it("clusters synthesized anchors and emits callouts without coloring a body", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [{
        part_code: "SCREW",
        bom_name: "调谐螺杆",
        occurrences: [],
        anchors_mm: [[0, 0, 0], [1, 0, 0]],
      }],
    );

    expect(view.process_only).toBe(true);
    expect(view.camera.pitch).toBeCloseTo(Math.PI / 2);
    expect(view.highlight).toEqual([]);
    expect(view.callouts).toHaveLength(1);
    expect(view.callouts[0]?.label).toBe("1 调谐螺杆");
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("merges coincident anchors across selected parts before assigning callout rails", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [
        { part_code: "SCREW-A", bom_name: "调谐螺杆", occurrences: [], anchors_mm: [[0, 0, 0]] },
        { part_code: "SCREW-B", bom_name: "调谐光杆", occurrences: [], anchors_mm: [[0, 0, 0]] },
      ],
    );

    expect(view.callouts).toHaveLength(1);
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("numbers up to 20 occurrence clusters on one zero-crossing rail", () => {
    const bodies = Array.from({ length: 20 }, (_, index) => ({
      name: `tap-${index + 1}`,
      bbox: {
        min: [0, index * 100, 0] as [number, number, number],
        max: [1, index * 100 + 1, 1] as [number, number, number],
      },
    }));
    const view = planOperationView(
      bodies,
      { active_parts: [], historical_occurrences: bodies.map((body) => body.name) },
      [800, 600],
      [{ part_code: "TAPS", bom_name: "抽头片", occurrences: bodies.map((body) => body.name) }],
    );

    expect(view.callouts).toHaveLength(20);
    expect(view.callouts[0]?.label).toMatch(/^1 /);
    expect(view.callouts[19]?.label).toMatch(/^20 /);
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("fits long labels to the callout box and keeps the quantity suffix", () => {
    const part: PartNodeDto = {
      part_code: "P1",
      bom_name: "调谐螺杆SGR8.926.000017",
      step_product_name: null,
      material_tier: "exact",
      bom_qty: 9.5,
      station_qty: 2,
      unit: "PCS",
      occurrences: ["Screw_1"],
      synthesized_anchors_mm: [],
    };
    const view = planOperationView(
      [{ name: "Screw_1", bbox: { min: [0, 0, 0], max: [10, 10, 10] } }],
      { active_parts: [part], historical_occurrences: [] },
      [800, 600],
    );

    expect(view.process_only).toBe(false);
    expect(view.camera.pitch).toBeLessThan(Math.PI / 2);
    expect(view.callouts[0]?.label).toBe("调谐螺杆S…×2");
    expect(Array.from(view.callouts[0]!.label)).toHaveLength(8);
  });

  it("marks truncated process-only labels with an ellipsis", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [0, 0, 0], max: [10, 10, 10] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [{ part_code: "P1", bom_name: "外壳零件名称非常长", occurrences: ["Housing"] }],
    );

    expect(view.callouts[0]?.label).toMatch(/^1 /);
    expect(Array.from(view.callouts[0]!.label)).toHaveLength(8);
  });
});
