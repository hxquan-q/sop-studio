import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { countSegmentCrossings, type CalloutPlacementDto, type PartNodeDto } from "../src/guardrails";
import {
  calloutSegmentAnchorPenalty,
  chooseProcessViewDirection,
  collectProcessViewCutawayBodies,
  layoutActivePartCallouts,
  measureProcessViewDirection,
  operationViewCommands,
  planOperationView,
  processViewProbeTargets,
  resolveSupportingBodyProxies,
  scoreProcessViewPickHits,
  selectProcessCalloutClusters,
  solveFourQuadrantCallouts,
  type ProcessViewPickSample,
} from "../src/op_view";

const countBoxOverlaps = (callouts: CalloutPlacementDto[]) => {
  let overlaps = 0;
  for (let i = 0; i < callouts.length; i += 1) {
    for (let j = i + 1; j < callouts.length; j += 1) {
      const a = callouts[i]!.box_rect_px;
      const b = callouts[j]!.box_rect_px;
      if (a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]) overlaps += 1;
    }
  }
  return overlaps;
};

const scorePositiveZ = (samples: ProcessViewPickSample[], envelopeBodies: string[] = []) =>
  scoreProcessViewPickHits(
    {
      "positive-z": samples,
      "negative-z": [],
      "positive-x": [],
      "negative-x": [],
      "positive-y": [],
      "negative-y": [],
    },
    new Set(envelopeBodies),
  ).positiveZ;

describe("planOperationView", () => {
  it("penalizes a leader segment that passes through another anchor", () => {
    const anchor: [number, number] = [100, 100];
    const topRailAttachment: [number, number] = [100, 20];

    expect(calloutSegmentAnchorPenalty(anchor, topRailAttachment, [[100, 60], anchor])).toBe(1e6);
    expect(calloutSegmentAnchorPenalty(anchor, topRailAttachment, [anchor])).toBe(0);
  });

  it("maps anchor-only parts to the smallest containing or nearest installed non-envelope body", () => {
    const bodies = [
      { name: "Housing", bbox: { min: [-100, -100, -100] as [number, number, number], max: [100, 100, 100] as [number, number, number] } },
      { name: "supportLarge", bbox: { min: [-2, -2, -2] as [number, number, number], max: [2, 2, 2] as [number, number, number] } },
      { name: "supportSmall", bbox: { min: [-1, -1, -1] as [number, number, number], max: [1, 1, 1] as [number, number, number] } },
      { name: "supportNear", bbox: { min: [35, -1, -1] as [number, number, number], max: [37, 1, 1] as [number, number, number] } },
      { name: "notInstalled", bbox: { min: [29, -1, -1] as [number, number, number], max: [31, 1, 1] as [number, number, number] } },
    ];
    const proxies = resolveSupportingBodyProxies(
      bodies,
      ["Housing", "supportLarge", "supportSmall", "supportNear"],
      [{ part_code: "SCREW", bom_name: "Screw", occurrences: [], anchors_mm: [[0, 0, 0], [30, 0, 0]] }],
      new Set(["Housing"]),
    );

    expect(proxies).toEqual([
      { anchor_mm: [0, 0, 0], body: "supportSmall" },
      { anchor_mm: [30, 0, 0], body: "supportNear" },
    ]);
    const part = { part_code: "SCREW", bom_name: "Screw", occurrences: [], anchors_mm: [[0, 0, 0], [30, 0, 0]] as [number, number, number][] };
    const view = planOperationView(
      bodies,
      { active_parts: [], historical_occurrences: ["Housing", "supportLarge", "supportSmall", "supportNear"] },
      [800, 600],
      [part],
      "positive-z",
      true,
      new Set(["Housing"]),
    );
    expect(view.proxy_bodies).toEqual(["supportSmall", "supportNear"]);
    expect(view.highlight).toEqual(["supportSmall", "supportNear"]);
    expect(processViewProbeTargets(view, [800, 600], bodies, [part]).find((target) => target.kind === "anchor"))
      .toMatchObject({ kind: "anchor", proxy_body: "supportSmall" });
  });

  it("keeps each probe anchor paired with its own supporting-body proxy", () => {
    const bodies = [
      { name: "Housing", bbox: { min: [-100, -100, -100] as [number, number, number], max: [100, 100, 100] as [number, number, number] } },
      { name: "supportA", bbox: { min: [-0.5, -0.5, -0.5] as [number, number, number], max: [0.5, 0.5, 0.5] as [number, number, number] } },
      { name: "supportB", bbox: { min: [4.5, -0.5, -0.5] as [number, number, number], max: [5.5, 0.5, 0.5] as [number, number, number] } },
    ];
    const part = {
      part_code: "SCREW",
      bom_name: "Screw",
      occurrences: [],
      anchors_mm: [[0, 0, 0], [5, 0, 0]] as [number, number, number][],
    };
    const view = planOperationView(
      bodies,
      { active_parts: [], historical_occurrences: ["Housing", "supportA", "supportB"] },
      [800, 600],
      [part],
      "positive-z",
      true,
      new Set(["Housing"]),
    );

    expect(view.anchor_proxies).toEqual([
      { anchor_mm: [0, 0, 0], body: "supportA" },
      { anchor_mm: [5, 0, 0], body: "supportB" },
    ]);
    expect(processViewProbeTargets(view, [800, 600], bodies, [part])
      .filter((target) => target.kind === "anchor"))
      .toEqual([
        { kind: "anchor", point: [0, 0, 0], proxy_body: "supportA" },
        { kind: "anchor", point: [5, 0, 0], proxy_body: "supportB" },
      ]);
  });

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

  it("assigns the closest fixed slots for a small noncrossing view", () => {
    const callouts = solveFourQuadrantCallouts([1200, 900], [
      { label: "Solder", anchor: [360, 280] },
      { label: "Nut", anchor: [380, 520] },
      { label: "Screw", anchor: [840, 340] },
    ]);

    expect(callouts.map(({ id, box_rect_px }) => [id, box_rect_px])).toEqual([
      ["callout_1", [8, 268, 160.00000000000003, 302]],
      ["callout_2", [8, 498, 160.00000000000003, 532]],
      ["callout_3", [1040, 314, 1192, 348]],
    ]);
  });

  it("keeps seven callout boxes on one rail from overlapping", () => {
    const callouts = solveFourQuadrantCallouts([800, 600], Array.from({ length: 7 }, (_, index) => ({
      label: `Part ${index + 1}`,
      anchor: [200 + index * 60, 50] as [number, number],
    })));

    expect(callouts).toHaveLength(7);
    for (let i = 0; i < callouts.length; i += 1) {
      for (let j = i + 1; j < callouts.length; j += 1) {
        const a = callouts[i]!.box_rect_px;
        const b = callouts[j]!.box_rect_px;
        expect(a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]).toBe(false);
      }
    }
  });

  it("assigns twenty crowded right-rail anchors without crossings or box overlaps", () => {
    const width = 720;
    const gutterW = Math.max(120, width * 0.14);
    const callouts = solveFourQuadrantCallouts([width, 560], Array.from({ length: 20 }, (_, index) => ({
      label: `Part ${index + 1}`,
      anchor: [width - gutterW - 14, 200 + index * 3] as [number, number],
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

  it("throws clearly when there are more callouts than fixed rail slots", () => {
    const anchors = Array.from({ length: 25 }, (_, index) => ({
      label: `Part ${index + 1}`,
      anchor: [700, 200] as [number, number],
    }));

    expect(() => solveFourQuadrantCallouts([720, 560], anchors))
      .toThrow("Four-quadrant callout solver has 22 slots for 25 callouts");
  });

  it("assigns eleven right-side callouts without residual crossings", () => {
    const width = 720;
    const gutterW = Math.max(120, width * 0.14);
    const anchors: Array<[number, number]> = [
      [700, 131.5755014680326],
      [700, 196.56554718501866],
      [700, 272.4126134067774],
      [700, 130.31538634561002],
      [700, 423.44139674678445],
      [700, 435.90441160835326],
      [700, 435.7168644294143],
      [700, 378.748841015622],
      [700, 399.5759984664619],
      [700, 443.8318577129394],
      [700, 427.94410064816475],
    ];
    const callouts = solveFourQuadrantCallouts([width, 560], anchors.map((anchor, index) => ({
      label: `Part ${index + 1}`,
      anchor: [width - gutterW - 14, anchor[1]],
    })));

    expect(callouts).toHaveLength(11);
    expect(countSegmentCrossings(callouts)).toBe(0);
    expect(countBoxOverlaps(callouts)).toBe(0);
  });

  it("accepts a crossing-reducing swap even when its slot has an anchor penalty", () => {
    const anchors: Array<[number, number]> = [
      [136.06279314123094, 297.00033587403595],
      [496.53187125362456, 277.20452919602394],
      [430.39900971762836, 249.41435913555324],
      [391.0151237268001, 257.0569562725723],
      [431.81451966427267, 249.15930756367743],
      [295.35391182638705, 391.4415104314685],
    ];

    expect(calloutSegmentAnchorPenalty(anchors[2]!, [602, 266.4], anchors)).toBe(1e6);

    const callouts = solveFourQuadrantCallouts([720, 560], anchors.map((anchor, index) => ({
      label: `Part ${index + 1}`,
      anchor,
    })));

    expect(countSegmentCrossings(callouts)).toBe(0);
  });

  it("keeps seeded random callout assignments crossing-free and non-overlapping", () => {
    let state = 0x5eed1234;
    const random = () => {
      state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
      return state / 0x100000000;
    };

    for (let trial = 0; trial < 300; trial += 1) {
      const size: [number, number] = trial < 150 ? [720, 560] : [1600, 1000];
      const [width, height] = size;
      const gutterW = Math.max(120, width * 0.14);
      const gutterH = Math.max(72, height * 0.14);
      const xMin = gutterW + 12;
      const xMax = width - gutterW - 12;
      const yMin = gutterH + 12;
      const yMax = height - gutterH - 12;
      const count = 1 + Math.floor(random() * 20);
      const anchors = Array.from({ length: count }, (_, index) => ({
        label: `Part ${trial + 1}-${index + 1}`,
        anchor: [
          xMin + random() * (xMax - xMin),
          yMin + random() * (yMax - yMin),
        ] as [number, number],
      }));
      const callouts = solveFourQuadrantCallouts(size, anchors);

      expect(callouts).toHaveLength(count);
      expect(countSegmentCrossings(callouts)).toBe(0);
      expect(countBoxOverlaps(callouts)).toBe(0);
    }
  });

  it("chooses the side with more visible highlight probes and keeps the connector edge at the bottom", () => {
    const empty = { positiveZ: 0, negativeZ: 0, positiveX: 0, negativeX: 0, positiveY: 0, negativeY: 0 };
    const direction = chooseProcessViewDirection({ ...empty, negativeZ: 1 });
    expect(direction).toBe("negative-z");
    expect(chooseProcessViewDirection({ ...empty, positiveZ: 1, negativeZ: 1 })).toBe("positive-z");
    expect(chooseProcessViewDirection(
      { ...empty, positiveZ: 1, negativeZ: 1 },
      { "positive-z": ["Cover"], "negative-z": [] },
    )).toBe("negative-z");
    expect(chooseProcessViewDirection(empty)).toBe("iso");

    const view = planOperationView(
      [{ name: "Screw", bbox: { min: [-2, -2, 1], max: [2, 2, 3] } }],
      { active_parts: [], historical_occurrences: ["Screw"] },
      [800, 600],
      [{ part_code: "P1", bom_name: "螺杆", occurrences: ["Screw"] }],
      direction,
    );
    expect(view.camera.yaw).toBeCloseTo(Math.PI);
    expect(view.camera.pitch).toBeCloseTo(-Math.PI / 2);
    const { forward, right } = {
      forward: [
        Math.sin(view.camera.yaw) * Math.cos(view.camera.pitch),
        Math.cos(view.camera.yaw) * Math.cos(view.camera.pitch),
        -Math.sin(view.camera.pitch),
      ],
      right: [Math.cos(view.camera.yaw), -Math.sin(view.camera.yaw), 0],
    };
    const screenUpY = right[2]! * forward[0]! - right[0]! * forward[2]!;
    expect(screenUpY).toBeGreaterThan(0.99);
  });

  it("rejects a cover hit 10 mm in front even inside the expanded body bbox", () => {
    const frontHit: ProcessViewPickSample = {
      target: {
        kind: "body",
        point: [0, 0, 0],
        body: "Screw",
        bbox: { min: [-1, -1, -13], max: [1, 1, 7] },
      },
      hit: { body: "Cover", point: [0, 0, 10] },
      origin: [0, 0, 100],
      dir: [0, 0, -1],
    };
    const behindHit: ProcessViewPickSample = {
      ...frontHit,
      hit: { body: "Cover", point: [0, 0, -40] },
    };

    expect(scorePositiveZ([frontHit], ["Cover"])).toBe(0);
    expect(scorePositiveZ([behindHit], ["Cover"])).toBe(0);
  });

  it("scores an anchor hit 40 mm behind it, but not one 50 mm in front", () => {
    const anchor: ProcessViewPickSample["target"] = {
      kind: "anchor",
      point: [0, 0, 0],
    };
    const origin: [number, number, number] = [0, 0, 100];
    const dir: [number, number, number] = [0, 0, -2];

    expect(scorePositiveZ([
      { target: anchor, hit: { body: "Post", point: [0, 0, -40] }, origin, dir },
      { target: anchor, hit: { body: "Cover", point: [0, 0, 50] }, origin, dir },
    ])).toBe(1);
  });

  it("does not score a body-target ray that misses the target and hits background behind it", () => {
    const target: ProcessViewPickSample["target"] = {
      kind: "body",
      point: [0, 0, 0],
      body: "Screw",
      bbox: { min: [-0.1, -0.1, -0.1], max: [0.1, 0.1, 0.1] },
    };

    expect(scorePositiveZ([{
      target,
      hit: { body: "Floor", depth: 140 },
      origin: [0, 0, 100],
      dir: [0, 0, -1],
    }])).toBe(0);
  });

  it("does not score a null hit or a hit with no usable depth", () => {
    const target: ProcessViewPickSample["target"] = {
      kind: "anchor",
      point: [0, 0, 0],
    };
    const base = {
      target,
      origin: [0, 0, 100] as [number, number, number],
      dir: [0, 0, -1] as [number, number, number],
    };

    expect(scorePositiveZ([
      { ...base, hit: null },
      { ...base, hit: { body: "Floor" } },
    ])).toBe(0);
  });

  it("does not count a body corner ray that misses the target and hits background behind it", () => {
    const target: ProcessViewPickSample["target"] = {
      kind: "body",
      point: [0, 0, 0],
      samples: [[0, 0, 0], [1, 1, -1], [1, -1, 1], [-1, 1, 1], [-1, -1, -1]],
      body: "Screw",
    };
    const origin: [number, number, number] = [0, 0, 100];
    const dir: [number, number, number] = [0, 0, -1];

    expect(scorePositiveZ([
      {
        target,
        targetId: 0,
        samplePoint: [0, 0, 0],
        hit: { body: "Cover", point: [0, 0, 10] },
        origin,
        dir,
      },
      {
        target,
        targetId: 0,
        samplePoint: [1, 1, -1],
        hit: { body: "Floor", point: [1, 1, -40] },
        origin,
        dir,
      },
    ])).toBe(0);
  });

  it("selects only occluders blocking at least two non-exempt targets", () => {
    const sample = (targetId: number, hitBody: string, targetProxy?: string): ProcessViewPickSample => ({
      target: {
        kind: "anchor",
        point: [0, 0, 0],
        ...(targetProxy ? { proxy_body: targetProxy } : {}),
      },
      targetId,
      hit: { body: hitBody, depth: 80 },
      origin: [0, 0, 100],
      dir: [0, 0, -1],
    });
    const blocked = [
      sample(0, "Cover"),
      sample(1, "Cover"),
      sample(0, "OneTarget"),
      sample(0, "Envelope"),
      sample(1, "Envelope"),
      sample(0, "Highlight"),
      sample(1, "Highlight"),
      sample(0, "Proxy"),
      sample(1, "Proxy"),
      sample(0, "TargetProxy", "TargetProxy"),
      sample(1, "TargetProxy", "TargetProxy"),
    ];

    expect(collectProcessViewCutawayBodies(blocked, {
      bodyNames: new Set(["Cover", "OneTarget", "Envelope", "Highlight", "Proxy", "TargetProxy"]),
      highlightBodies: new Set(["Highlight", "Proxy"]),
      envelopeBodies: new Set(["Envelope"]),
    })).toEqual(["Cover"]);
  });

  it("peels stacked covers in two rounds and reveals body targets", async () => {
    const bodies = [
      { name: "TargetA", bbox: { min: [-2, -2, -2] as [number, number, number], max: [2, 2, 2] as [number, number, number] } },
      { name: "TargetB", bbox: { min: [8, -2, -2] as [number, number, number], max: [12, 2, 2] as [number, number, number] } },
      { name: "OuterPlate", bbox: { min: [-3, -3, -3] as [number, number, number], max: [13, 3, 3] as [number, number, number] } },
      { name: "InnerPlate", bbox: { min: [-3, -3, -3] as [number, number, number], max: [13, 3, 3] as [number, number, number] } },
    ];
    const view = {
      camera: { target: [0, 0, 0] as [number, number, number], yaw: 0, pitch: Math.PI / 2, distance: 100 },
      process_only: true,
      highlight: ["TargetA", "TargetB"],
      context: ["OuterPlate", "InnerPlate"],
      callouts: [],
      active_bboxes_px: [],
    };
    const parts = [
      { part_code: "PA", bom_name: "Screw A", occurrences: ["TargetA"] },
      { part_code: "PB", bom_name: "Screw B", occurrences: ["TargetB"] },
    ];
    const targets = processViewProbeTargets(view, [800, 600], bodies, parts);
    const stage2Samples = [
      ...targets.map((target) => ({ target, point: target.point })),
      ...targets.flatMap((target) =>
        target.kind === "body" ? (target.samples ?? []).slice(1).map((point) => ({ target, point })) : [],
      ),
    ];
    const callLog: Array<{ hidden: string[]; rayCount: number }> = [];
    const runner = async (_bin: string, scriptPath: string) => {
      const script = JSON.parse(readFileSync(scriptPath, "utf8")) as {
        commands: Array<{ command: string; params: { items?: string[]; rays?: Array<{ origin: number[]; dir: number[] }> } }>;
      };
      const hidden = script.commands.flatMap((command) =>
        command.command === "browser.visibility" ? command.params.items ?? [] : [],
      );
      const rays = script.commands.find((command) => command.command === "view.pick")!.params.rays!;
      const stage1 = hidden.length === 0;
      const callIndex = callLog.length;
      callLog.push({ hidden, rayCount: rays.length });
      const hits = rays.map((ray, index) => {
        const isNegativeZ = ray.dir[2] === 1 && ray.dir[0] === 0 && ray.dir[1] === 0;
        if (!isNegativeZ) return null;
        const probe = stage1
          ? { target: targets[Math.floor(index / 6)]!, point: targets[Math.floor(index / 6)]!.point }
          : stage2Samples[index]!;
        if (hidden.includes("OuterPlate") && hidden.includes("InnerPlate")) {
          return { body: probe.target.body, point: probe.point };
        }
        const body = hidden.includes("OuterPlate") ? "InnerPlate" : "OuterPlate";
        return {
          body,
          point: probe.point.map((coordinate, axis) => coordinate - ray.dir[axis]! * 10),
        };
      });
      return JSON.stringify([{ frame: "rays", hits }]);
    };
    const measurement = await measureProcessViewDirection(
      "solidcraft",
      "model.step",
      bodies.map((body) => body.name),
      bodies,
      view,
      parts,
      new Set(),
      [800, 600],
      runner,
      1,
    );

    expect(measurement.scores.negativeZ).toBe(2);
    expect(measurement.cutawayByDirection?.["negative-z"]).toEqual(["OuterPlate", "InnerPlate"]);
    expect(chooseProcessViewDirection(measurement.scores, measurement.cutawayByDirection)).toBe("negative-z");
    expect(callLog).toHaveLength(4);
    expect(callLog[1]?.hidden).toContain("OuterPlate");
    expect(callLog[2]?.hidden).toEqual(expect.arrayContaining(["OuterPlate", "InnerPlate"]));
    expect(callLog[3]?.hidden).toEqual([]);
    expect(callLog.every(({ rayCount }) => rayCount <= 120)).toBe(true);
  });

  it("counts anchor misses after peeling covers and selects that direction over ISO", async () => {
    const bodies = [{
      name: "Cover",
      bbox: { min: [-200, -200, -200] as [number, number, number], max: [200, 200, 200] as [number, number, number] },
    }];
    const view = {
      camera: { target: [0, 0, 0] as [number, number, number], yaw: 0, pitch: Math.PI / 2, distance: 400 },
      process_only: true,
      highlight: [],
      context: ["Cover"],
      callouts: [],
      active_bboxes_px: [],
    };
    const parts = [{
      part_code: "ANCHORS",
      bom_name: "Anchor",
      occurrences: [],
      anchors_mm: [[0, 0, 0] as [number, number, number], [100, 0, 0] as [number, number, number]],
    }];
    const runner = async (_bin: string, scriptPath: string) => {
      const script = JSON.parse(readFileSync(scriptPath, "utf8")) as {
        commands: Array<{ command: string; params: { items?: string[]; rays?: Array<{ origin: number[]; dir: number[] }> } }>;
      };
      const hidden = script.commands.flatMap((command) =>
        command.command === "browser.visibility" ? command.params.items ?? [] : [],
      );
      const rays = script.commands.find((command) => command.command === "view.pick")!.params.rays!;
      const hits = rays.map((ray, index) => {
        const target = parts[0]!.anchors_mm![Math.floor(index / (hidden.length ? 1 : 6))]!;
        const isNegativeZ = ray.dir[2] === 1 && ray.dir[0] === 0 && ray.dir[1] === 0;
        if (hidden.includes("Cover") || !isNegativeZ) return null;
        const rayLength = Math.hypot(...ray.dir);
        const targetDepth = target.reduce(
          (sum, coordinate, axis) => sum + (coordinate - ray.origin[axis]!) * ray.dir[axis]!,
          0,
        ) / rayLength;
        return { body: "Cover", depth: targetDepth - 10 };
      });
      return JSON.stringify([{ frame: "rays", hits }]);
    };
    const measurement = await measureProcessViewDirection(
      "solidcraft",
      "model.step",
      ["Cover"],
      bodies,
      view,
      parts,
      new Set(),
      [800, 600],
      runner,
    );

    expect(measurement.cutawayByDirection?.["negative-z"]).toEqual(["Cover"]);
    expect(measurement.scores.negativeZ).toBe(2);
    expect(measurement.scores.positiveZ).toBe(0);
    expect(chooseProcessViewDirection(measurement.scores, measurement.cutawayByDirection)).toBe("negative-z");
  });

  it("probes corners when the center ray passes through an opening", async () => {
    const bodies = [{
      name: "Ring",
      bbox: { min: [-2, -2, -2] as [number, number, number], max: [2, 2, 2] as [number, number, number] },
    }];
    const view = {
      camera: { target: [0, 0, 0] as [number, number, number], yaw: 0, pitch: Math.PI / 2, distance: 100 },
      process_only: true,
      highlight: ["Ring"],
      context: [],
      callouts: [],
      active_bboxes_px: [],
    };
    const parts = [{ part_code: "RING", bom_name: "Ring part", occurrences: ["Ring"] }];
    const runner = async (_bin: string, scriptPath: string) => {
      const script = JSON.parse(readFileSync(scriptPath, "utf8")) as {
        commands: Array<{ command: string; params: { rays?: Array<{ origin: number[]; dir: number[] }> } }>;
      };
      const rays = script.commands.find((command) => command.command === "view.pick")!.params.rays!;
      const hits = rays.map((ray) => {
        const isNegativeZ = ray.dir[2] === 1 && ray.dir[0] === 0 && ray.dir[1] === 0;
        if (!isNegativeZ) return null;
        if (Math.abs(ray.origin[0]!) < 0.5 && Math.abs(ray.origin[1]!) < 0.5) return null;
        return { body: "Ring", point: [ray.origin[0], ray.origin[1], 1] };
      });
      return JSON.stringify([{ frame: "rays", hits }]);
    };
    const measurement = await measureProcessViewDirection(
      "solidcraft",
      "model.step",
      ["Ring"],
      bodies,
      view,
      parts,
      new Set(),
      [800, 600],
      runner,
    );

    expect(measurement.scores.negativeZ).toBe(1);
    expect(chooseProcessViewDirection(measurement.scores, measurement.cutawayByDirection)).toBe("negative-z");
  });

  it("bounds A06-scale probing and preserves stage-one scores for non-candidates", async () => {
    const targetNames = Array.from({ length: 20 }, (_, index) => `Target${index}`);
    const targetBodies = targetNames.map((name, index) => ({
      name,
      bbox: {
        min: [index * 10, 0, 0] as [number, number, number],
        max: [index * 10 + 2, 2, 2] as [number, number, number],
      },
    }));
    const bodies = [
      ...targetBodies,
      {
        name: "Outer",
        bbox: { min: [-1000, -1000, -1000] as [number, number, number], max: [10_000, 1000, 1000] as [number, number, number] },
      },
    ];
    const anchors = Array.from({ length: 20 }, (_, index) => [5000 + index * 200, 0, 0] as [number, number, number]);
    const parts = [
      ...targetNames.map((name, index) => ({
        part_code: `BODY${index}`,
        bom_name: `Body ${index}`,
        occurrences: [name],
      })),
      { part_code: "ANCHORS", bom_name: "Anchor", occurrences: [], anchors_mm: anchors },
    ];
    const view = {
      camera: { target: [0, 0, 0] as [number, number, number], yaw: 0, pitch: Math.PI / 2, distance: 5000 },
      process_only: true,
      highlight: targetNames,
      context: ["Outer"],
      callouts: [],
      active_bboxes_px: [],
    };
    const size: [number, number] = [800, 600];
    const targets = processViewProbeTargets(view, size, bodies, parts);
    const stage2Samples = [
      ...targets.map((target) => ({ target, point: target.point })),
      ...targets.flatMap((target) =>
        target.kind === "body" ? (target.samples ?? []).slice(1).map((point) => ({ target, point })) : [],
      ),
    ];
    const callLog: Array<{ hidden: string[]; rays: Array<{ origin: number[]; dir: number[] }> }> = [];
    const runner = async (_bin: string, scriptPath: string) => {
      const script = JSON.parse(readFileSync(scriptPath, "utf8")) as {
        commands: Array<{ command: string; params: { items?: string[]; rays?: Array<{ origin: number[]; dir: number[] }> } }>;
      };
      const hidden = script.commands.flatMap((command) =>
        command.command === "browser.visibility" ? command.params.items ?? [] : [],
      );
      const rays = script.commands.find((command) => command.command === "view.pick")!.params.rays!;
      const callIndex = callLog.length;
      callLog.push({ hidden, rays });
      const stage2 = hidden.includes("Outer");
      const hits = rays.map((ray, index) => {
        const isNegativeZ = ray.dir[2] === 1 && ray.dir[0] === 0 && ray.dir[1] === 0;
        if (stage2) {
          if (!isNegativeZ) return null;
          const probe = stage2Samples[index]!;
          return probe.target.kind === "body" ? { body: probe.target.body, point: probe.point } : null;
        }
        const targetIndex = callIndex * 20 + Math.floor(index / 6);
        const target = targets[targetIndex]!;
        if (isNegativeZ) {
          return {
            body: "Outer",
            point: target.point.map((coordinate, axis) => coordinate - ray.dir[axis]! * 10),
          };
        }
        const isPositiveX = ray.dir[0] === -1 && ray.dir[1] === 0 && ray.dir[2] === 0;
        if (isPositiveX && targetIndex === 0 && target.kind === "body") {
          return { body: target.body, point: target.point };
        }
        return null;
      });
      return JSON.stringify([{ frame: "rays", hits }]);
    };
    const measurement = await measureProcessViewDirection(
      "solidcraft",
      "model.step",
      bodies.map((body) => body.name),
      bodies,
      view,
      parts,
      new Set(),
      size,
      runner,
      1,
    );
    const expectedStage1Calls = Math.ceil(targets.length * 6 / 120);
    const stage1Calls = callLog.slice(0, expectedStage1Calls);

    expect(targets).toHaveLength(40);
    expect(targets.filter((target) => target.kind === "body")).toHaveLength(20);
    expect(targets.filter((target) => target.kind === "anchor")).toHaveLength(20);
    expect(stage1Calls).toHaveLength(expectedStage1Calls);
    expect(stage1Calls.every(({ hidden }) => hidden.length === 0)).toBe(true);
    expect(stage1Calls.reduce((total, call) => total + call.rays.length, 0)).toBe(targets.length * 6);
    expect(callLog.every((call) => call.rays.length <= 120)).toBe(true);
    expect(callLog.length).toBeLessThanOrEqual(expectedStage1Calls + 2 * 2);
    expect(measurement.scores.negativeZ).toBe(40);
    expect(measurement.scores.positiveX).toBe(1);
    expect(measurement.cutawayByDirection?.["positive-x"]).toEqual([]);
  });

  it("fans picks out into bounded parallel chunks without scrambling hit order", async () => {
    const targetNames = Array.from({ length: 12 }, (_, index) => `FanTarget${index}`);
    const bodies = targetNames.map((name, index) => ({
      name,
      bbox: {
        min: [index * 10, 0, 0] as [number, number, number],
        max: [index * 10 + 2, 2, 2] as [number, number, number],
      },
    }));
    const parts = targetNames.map((name, index) => ({
      part_code: `FAN${index}`,
      bom_name: `Fan ${index}`,
      occurrences: [name],
    }));
    const view = {
      camera: { target: [0, 0, 0] as [number, number, number], yaw: 0, pitch: Math.PI / 2, distance: 500 },
      process_only: true,
      highlight: targetNames,
      context: [],
      callouts: [],
      active_bboxes_px: [],
    };
    const rayCounts: number[] = [];
    let parallelCalls = 0;
    let inFlight = 0;
    let startOrder = 0;
    const runner = async (_bin: string, scriptPath: string) => {
      const script = JSON.parse(readFileSync(scriptPath, "utf8")) as {
        commands: Array<{ command: string; params: { rays?: Array<{ origin: number[]; dir: number[] }> } }>;
      };
      const rays = script.commands.find((command) => command.command === "view.pick")!.params.rays!;
      rayCounts.push(rays.length);
      inFlight += 1;
      parallelCalls = Math.max(parallelCalls, inFlight);
      // Descending delays force chunks to finish in reverse start order, so a
      // completion-order hit reassembly bug scrambles the scores this test asserts.
      startOrder += 1;
      await new Promise((resolve) => setTimeout(resolve, Math.max(1, 30 - startOrder * 4)));
      // Stage-two refinement probes a single direction per run; nulling those runs
      // keeps refinement from rescuing hits that scrambled stage-one ordering lost.
      const stage2Run = rays.every((ray) =>
        ray.dir[0] === rays[0]!.dir[0] && ray.dir[1] === rays[0]!.dir[1] && ray.dir[2] === rays[0]!.dir[2],
      );
      const hits = rays.map((ray) => {
        const isNegativeZ = ray.dir[2] === 1 && ray.dir[0] === 0 && ray.dir[1] === 0;
        if (!isNegativeZ || stage2Run) return null;
        const index = Math.round((ray.origin[0]! - 1) / 10);
        const body = targetNames[index];
        if (body === undefined || Math.abs(ray.origin[1]! - 1) > 0.001) return null;
        return { body, point: [ray.origin[0], ray.origin[1], 1] };
      });
      inFlight -= 1;
      return JSON.stringify([{ frame: "rays", hits }]);
    };
    const measurement = await measureProcessViewDirection(
      "solidcraft",
      "model.step",
      targetNames,
      bodies,
      view,
      parts,
      new Set(),
      [800, 600],
      runner,
      6,
    );

    expect(measurement.scores.negativeZ).toBe(12);
    const stage1Counts = rayCounts.slice(0, 6);
    expect(stage1Counts).toHaveLength(6);
    expect(Math.max(...stage1Counts)).toBeLessThanOrEqual(Math.ceil(12 * 6 / 6));
    expect(stage1Counts.reduce((total, count) => total + count, 0)).toBe(12 * 6);
    expect(parallelCalls).toBeGreaterThan(1);
  });

  it("keeps the 40-target worst case within six 120-ray runner calls", async () => {
    const targetNames = Array.from({ length: 20 }, (_, index) => `WorstTarget${index}`);
    const targetBodies = targetNames.map((name, index) => ({
      name,
      bbox: {
        min: [index * 10, 0, 0] as [number, number, number],
        max: [index * 10 + 2, 2, 2] as [number, number, number],
      },
    }));
    const coverNames = ["OuterZ", "InnerZ", "OuterX", "InnerX"];
    const covers = coverNames.map((name) => ({
      name,
      bbox: {
        min: [-1000, -1000, -1000] as [number, number, number],
        max: [10_000, 1000, 1000] as [number, number, number],
      },
    }));
    const bodies = [...targetBodies, ...covers];
    const anchors = Array.from({ length: 20 }, (_, index) => [5000 + index * 200, 0, 0] as [number, number, number]);
    const parts = [
      ...targetNames.map((name, index) => ({
        part_code: `WORSTBODY${index}`,
        bom_name: `Body ${index}`,
        occurrences: [name],
      })),
      { part_code: "WORSTANCHORS", bom_name: "Anchor", occurrences: [], anchors_mm: anchors },
    ];
    const view = {
      camera: { target: [0, 0, 0] as [number, number, number], yaw: 0, pitch: Math.PI / 2, distance: 5000 },
      process_only: true,
      highlight: targetNames,
      context: coverNames,
      callouts: [],
      active_bboxes_px: [],
    };
    const size: [number, number] = [800, 600];
    const targets = processViewProbeTargets(view, size, bodies, parts);
    const stage2Probes = [
      ...targets.map((target, targetId) => ({ target, targetId, samplePoint: target.point })),
      ...targets.flatMap((target, targetId) =>
        target.kind === "body"
          ? (target.samples ?? []).slice(1).map((samplePoint) => ({ target, targetId, samplePoint }))
          : [],
      ),
    ];
    const callLog: Array<{ hidden: string[]; rays: Array<{ origin: number[]; dir: number[] }> }> = [];
    const runner = async (_bin: string, scriptPath: string) => {
      const script = JSON.parse(readFileSync(scriptPath, "utf8")) as {
        commands: Array<{ command: string; params: { items?: string[]; rays?: Array<{ origin: number[]; dir: number[] }> } }>;
      };
      const hidden = script.commands.flatMap((command) =>
        command.command === "browser.visibility" ? command.params.items ?? [] : [],
      );
      const rays = script.commands.find((command) => command.command === "view.pick")!.params.rays!;
      const callIndex = callLog.length;
      callLog.push({ hidden, rays });
      const isPositiveZ = (ray: { dir: number[] }) => ray.dir[0] === 0 && ray.dir[1] === 0 && ray.dir[2] === -1;
      const isPositiveX = (ray: { dir: number[] }) => ray.dir[0] === -1 && ray.dir[1] === 0 && ray.dir[2] === 0;
      const isStage2 = hidden.some((name) => name === "OuterZ" || name === "OuterX");
      const activeOuter = hidden.includes("OuterZ") ? "OuterZ" : hidden.includes("OuterX") ? "OuterX" : undefined;
      const activeInner = activeOuter === "OuterZ" ? "InnerZ" : activeOuter === "OuterX" ? "InnerX" : undefined;
      const innerIsHidden = activeInner !== undefined && hidden.includes(activeInner);
      const hits = rays.map((ray, index) => {
        if (isStage2) {
          const probe = stage2Probes[index]!;
          if (!innerIsHidden) {
            return {
              body: activeInner,
              point: probe.samplePoint.map((coordinate, axis) => coordinate - ray.dir[axis]! * 10),
            };
          }
          return probe.target.kind === "body"
            ? { body: probe.target.body, point: probe.samplePoint }
            : null;
        }

        const target = targets[callIndex * 20 + Math.floor(index / 6)]!;
        if (isPositiveZ(ray)) {
          return {
            body: "OuterZ",
            point: target.point.map((coordinate, axis) => coordinate - ray.dir[axis]! * 10),
          };
        }
        if (isPositiveX(ray)) {
          return {
            body: "OuterX",
            point: target.point.map((coordinate, axis) => coordinate - ray.dir[axis]! * 10),
          };
        }
        return target.kind === "body" ? { body: target.body, point: target.point } : null;
      });
      return JSON.stringify([{ frame: "rays", hits }]);
    };
    const measurement = await measureProcessViewDirection(
      "solidcraft",
      "model.step",
      bodies.map((body) => body.name),
      bodies,
      view,
      parts,
      new Set(),
      size,
      runner,
      1,
    );
    const stage1Calls = callLog.filter(({ hidden }) => !hidden.some((name) => name === "OuterZ" || name === "OuterX"));
    const stage2Calls = callLog.filter(({ hidden }) => hidden.some((name) => name === "OuterZ" || name === "OuterX"));

    expect(targets).toHaveLength(40);
    expect(stage1Calls).toHaveLength(Math.ceil(targets.length * 6 / 120));
    expect(stage1Calls.reduce((total, call) => total + call.rays.length, 0)).toBe(targets.length * 6);
    expect(stage2Calls).toHaveLength(4);
    expect(callLog).toHaveLength(6);
    expect(callLog.length).toBeLessThanOrEqual(Math.ceil(targets.length * 6 / 120) + 2 * 2);
    expect(callLog.every((call) => call.rays.length <= 120)).toBe(true);
    expect(stage2Calls.filter(({ hidden }) => hidden.includes("OuterZ"))).toHaveLength(2);
    expect(stage2Calls.filter(({ hidden }) => hidden.includes("OuterX"))).toHaveLength(2);
    expect(stage2Calls.filter(({ hidden }) => hidden.includes("InnerZ"))).toHaveLength(1);
    expect(stage2Calls.filter(({ hidden }) => hidden.includes("InnerX"))).toHaveLength(1);
    expect(measurement.cutawayByDirection?.["positive-z"]).toEqual(["OuterZ", "InnerZ"]);
    expect(measurement.cutawayByDirection?.["positive-x"]).toEqual(["OuterX", "InnerX"]);
  });

  it("scores exact target and proxy body hits even when they are in front of the target", () => {
    expect(scorePositiveZ([
      {
        target: { kind: "body", point: [0, 0, 0], body: "Screw" },
        hit: { body: "Screw (stp:1/Screw:2)", point: [0, 0, 50] },
        origin: [0, 0, 100],
        dir: [0, 0, -1],
      },
      {
        target: { kind: "anchor", point: [0, 0, 0], proxy_body: "Support" },
        hit: { body: "Support (stp:1/Support:2)", point: [0, 0, 50] },
        origin: [0, 0, 100],
        dir: [0, 0, -1],
      },
    ])).toBe(2);
  });

  it("uses all highlighted body centres and one exact anchor per projected cluster", () => {
    const bodies = [
      { name: "Screw", bbox: { min: [20, 20, 20] as [number, number, number], max: [22, 22, 22] as [number, number, number] } },
      { name: "Housing", bbox: { min: [-500, -500, -500] as [number, number, number], max: [500, 500, 500] as [number, number, number] } },
    ];
    const anchors = Array.from({ length: 157 }, (_, index) => [index * 10_000, 0, 0] as [number, number, number]);
    const parts = [{ part_code: "P1", bom_name: "调谐螺杆", occurrences: ["Screw"], anchors_mm: anchors }];
    const size: [number, number] = [800, 600];
    const view = planOperationView(
      bodies,
      { active_parts: [], historical_occurrences: ["Screw", "Housing"] },
      size,
      parts,
      "positive-z",
    );

    const targets = processViewProbeTargets(view, size, bodies, parts);
    expect(targets).toHaveLength(21);
    expect(targets[0]).toMatchObject({ kind: "body", point: [21, 21, 21] });
    expect(targets[0]?.samples).toEqual([
      [21, 21, 21],
      [20.5, 20.5, 20.5],
      [21.5, 21.5, 20.5],
      [21.5, 20.5, 21.5],
      [20.5, 21.5, 21.5],
    ]);
    expect(targets.slice(1).every((target) =>
      target.kind === "anchor" && target.point[1] === 0 && target.point[2] === 0,
    )).toBe(true);
  });

  it("keeps anchor-only screw positions apart at the 16-pixel merge radius", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-125, -125, -10], max: [125, 125, 10] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [{
        part_code: "S1",
        bom_name: "调谐螺杆",
        occurrences: [],
        anchors_mm: [[0, 0, 0], [20, 0, 0]],
      }],
      "positive-z",
    );

    expect(view.callouts).toHaveLength(2);
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("builds a projection-only process view without laying out callouts", () => {
    const bodies = [
      { name: "Housing", bbox: { min: [0, 0, 0] as [number, number, number], max: [100, 100, 100] as [number, number, number] } },
      { name: "Screw_1", bbox: { min: [10, 10, 10] as [number, number, number], max: [15, 15, 15] as [number, number, number] } },
    ];
    const parts = [{
      part_code: "SCREW",
      bom_name: "è°ƒè°èžºæ†",
      occurrences: ["Screw_1"],
      anchors_mm: [[12, 12, 12] as [number, number, number]],
    }];
    const view = planOperationView(
      bodies,
      { active_parts: [], historical_occurrences: ["Housing", "Screw_1"] },
      [800, 600],
      parts,
      "positive-z",
      false,
    );

    expect(view.callouts).toEqual([]);
    expect(view.highlight).toEqual(["Screw_1"]);
    expect(processViewProbeTargets(view, [800, 600], bodies, parts)).toContainEqual(expect.objectContaining({
      kind: "body",
      point: [12.5, 12.5, 12.5],
      body: "Screw_1",
    }));
  });

  it("renders process-only context as light grey x-ray", () => {
    const commands = operationViewCommands({
      camera: { target: [0, 0, 0], yaw: 0, pitch: 0, distance: 1 },
      process_only: true,
      highlight: ["Tap"],
      context: ["Housing"],
      callouts: [],
      active_bboxes_px: [],
    }, ["Tap", "Housing"]);
    expect(commands.find((command) => command.command === "appearance.assign")).toMatchObject({
      params: { bodies: ["Housing"], color: "#c9ced6", opacity: 0.35 },
    });
  });

  it("hides cutaway bodies and excludes them from context appearance", () => {
    const commands = operationViewCommands({
      camera: { target: [0, 0, 0], yaw: 0, pitch: 0, distance: 1 },
      process_only: true,
      highlight: ["Target"],
      context: ["Housing", "Cover"],
      cutaway: ["Cover"],
      callouts: [],
      active_bboxes_px: [],
    }, ["Target", "Housing", "Cover"]);

    expect(commands).toContainEqual({
      command: "browser.visibility",
      params: { items: ["Cover"], visible: false },
    });
    expect(commands).toContainEqual({
      command: "appearance.assign",
      params: { bodies: ["Housing"], color: "#c9ced6", opacity: 0.35 },
    });
  });

  it("removes cutaway bodies from the planned process-only context", () => {
    const view = planOperationView(
      [
        { name: "Target", bbox: { min: [-1, -1, -1], max: [1, 1, 1] } },
        { name: "Cover", bbox: { min: [2, 2, 2], max: [3, 3, 3] } },
        { name: "Housing", bbox: { min: [10, 10, 10], max: [20, 20, 20] } },
      ],
      { active_parts: [], historical_occurrences: ["Target", "Cover", "Housing"] },
      [800, 600],
      [{ part_code: "P1", bom_name: "Target", occurrences: ["Target"] }],
      "positive-z",
      true,
      undefined,
      ["Cover"],
    );

    expect(view.cutaway).toEqual(["Cover"]);
    expect(view.context).toEqual(["Housing"]);
  });

  it("frames the installed context without letting hidden eval bodies change the zoom", () => {
    const bodies = [
      { name: "Housing", bbox: { min: [-100, -200, 0] as [number, number, number], max: [100, 200, 30] as [number, number, number] } },
      { name: "Screw", bbox: { min: [0, -100, 30] as [number, number, number], max: [10, -90, 40] as [number, number, number] } },
    ];
    const slice = { active_parts: [], historical_occurrences: ["Housing", "Screw"] };
    const parts = [{ part_code: "P1", bom_name: "螺杆", occurrences: ["Screw"] }];
    const view = planOperationView(bodies, slice, [800, 600], parts, "negative-z");
    const withHiddenBody = planOperationView(
      [...bodies, { name: "Future", bbox: { min: [10_000, 10_000, 0], max: [20_000, 20_000, 10] } }],
      slice,
      [800, 600],
      parts,
      "negative-z",
    );

    expect(withHiddenBody.camera.distance).toBeCloseTo(view.camera.distance);
    expect(withHiddenBody.camera.target).toEqual(view.camera.target);
  });

  it("centers process-only framing on the highlighted bodies", () => {
    const view = planOperationView(
      [
        { name: "Housing", bbox: { min: [100, -100, 0] as [number, number, number], max: [300, 100, 20] as [number, number, number] } },
        { name: "Tap", bbox: { min: [-80, -10, 0] as [number, number, number], max: [-60, 10, 10] as [number, number, number] } },
      ],
      { active_parts: [], historical_occurrences: ["Housing", "Tap"] },
      [800, 600],
      [{ part_code: "P1", bom_name: "抽头片", occurrences: ["Tap"] }],
      "negative-z",
    );

    expect(Math.abs(view.camera.target[0] - -70)).toBeLessThan(Math.abs(view.camera.target[0] - 200));
  });

  it("frames process-only target anchors inside the callout gutters", () => {
    const size: [number, number] = [720, 560];
    const [width, height] = size;
    const gutterW = Math.max(120, width * 0.14);
    const gutterH = Math.max(72, height * 0.14);
    const view = planOperationView(
      [
        {
          name: "LeftTarget",
          bbox: { min: [-1000, -10, 0] as [number, number, number], max: [-990, 10, 10] as [number, number, number] },
        },
        {
          name: "RightTarget",
          bbox: { min: [990, -10, 0] as [number, number, number], max: [1000, 10, 10] as [number, number, number] },
        },
      ],
      { active_parts: [], historical_occurrences: ["LeftTarget", "RightTarget"] },
      size,
      [
        { part_code: "LEFT", bom_name: "Left target", occurrences: ["LeftTarget"], anchors_mm: [[-995, 0, 5]] },
        { part_code: "RIGHT", bom_name: "Right target", occurrences: ["RightTarget"], anchors_mm: [[995, 0, 5]] },
      ],
      "positive-z",
    );
    const points = view.callouts.flatMap(({ anchor_px, member_anchors_px }) => [
      anchor_px,
      ...(member_anchors_px ?? []),
    ]);

    expect(view.callouts).toHaveLength(2);
    expect(view.callouts.every(({ member_anchors_px }) => member_anchors_px?.length === 2)).toBe(true);
    expect(points.length).toBeGreaterThan(view.callouts.length);
    for (const [x, y] of points) {
      expect(x).toBeGreaterThanOrEqual(gutterW + 12);
      expect(x).toBeLessThanOrEqual(width - gutterW - 12);
      expect(y).toBeGreaterThanOrEqual(gutterH + 12);
      expect(y).toBeLessThanOrEqual(height - gutterH - 12);
    }
  });

  it("keeps projection-only process views at the pre-callout frame", () => {
    const size: [number, number] = [800, 600];
    const bodies = [{
      name: "Target",
      bbox: { min: [-500, -500, 0] as [number, number, number], max: [500, 500, 0] as [number, number, number] },
    }];
    const slice = { active_parts: [], historical_occurrences: ["Target"] };
    const parts = [{ part_code: "P1", bom_name: "Target", occurrences: ["Target"] }];
    const probeView = planOperationView(bodies, slice, size, parts, "positive-z", false);
    const calloutView = planOperationView(bodies, slice, size, parts, "positive-z");
    const legacyFit = Math.min((size[0] - 200 - 24) / 1000, (size[1] - 48) / 1000);
    const legacyDistance = size[1] / (0.8 * legacyFit * 0.8);

    expect(probeView.callouts).toEqual([]);
    expect(probeView.camera.distance).toBeCloseTo(legacyDistance);
    expect(probeView.camera.distance).not.toBeCloseTo(calloutView.camera.distance, 3);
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

  it("uses a crossing-free slot permutation for three crossing active-part anchors", () => {
    const anchors = [
      { label: "Part 1", anchor: [-50, 0] as [number, number] },
      { label: "Part 2", anchor: [-50, 100] as [number, number] },
      { label: "Part 3", anchor: [0, 200] as [number, number] },
    ];

    const ySortedSlots = anchors.map(({ label, anchor }, index) => {
      const top = 212 + index * 70;
      return {
        id: `callout_${index + 1}`,
        label,
        anchor_px: anchor,
        box_rect_px: [24, top, 176, top + 36] as [number, number, number, number],
        visible: true,
      };
    });
    expect(countSegmentCrossings(ySortedSlots)).toBe(1);

    const callouts = layoutActivePartCallouts(600, anchors);

    expect(countSegmentCrossings(callouts)).toBe(0);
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
      "positive-z",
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
      params: { bodies: ["Housing"], color: "#c9ced6", opacity: 0.35 },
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
      "positive-z",
    );

    expect(view.process_only).toBe(true);
    expect(view.camera.pitch).toBeCloseTo(Math.PI / 2);
    expect(view.highlight).toEqual([]);
    expect(view.callouts).toHaveLength(1);
    expect(view.callouts[0]?.label).toBe("1 调谐螺杆×2");
    expect(view.callouts[0]?.member_anchors_px).toHaveLength(2);
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("clusters coincident anchors from different selected parts with a mixed label", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [
        { part_code: "SCREW-A", bom_name: "A", occurrences: [], anchors_mm: [[0, 0, 0]] },
        { part_code: "SCREW-B", bom_name: "B", occurrences: [], anchors_mm: [[0, 0, 0]] },
      ],
      "positive-z",
    );

    expect(view.callouts).toHaveLength(1);
    expect(view.callouts[0]?.label).toBe("1 A等×2");
    expect(view.callouts[0]?.member_anchors_px).toHaveLength(2);
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("uses the trimmed BOM base name for process-only labels", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [{
        part_code: "TAP",
        bom_name: "  抽头片\\SGR80409777-D_V100  ",
        occurrences: [],
        anchors_mm: [[0, 0, 0]],
      }],
      "positive-z",
    );

    expect(view.callouts[0]?.label).toBe("1 抽头片");
  });

  it("uses one base name for mixed clusters whose members share it", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [
        { part_code: "TAP-A", bom_name: "抽头片\\PART-A", occurrences: [], anchors_mm: [[0, 0, 0]] },
        { part_code: "TAP-B", bom_name: "抽头片\\PART-B", occurrences: [], anchors_mm: [[0, 0, 0]] },
      ],
      "positive-z",
    );

    expect(view.callouts[0]?.label).toBe("1 抽头片×2");
  });

  it("preserves the mixed suffix when different base names leave no room for a name", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [
        { part_code: "TAP", bom_name: "抽头片\\PART-A", occurrences: [], anchors_mm: [[0, 0, 0]] },
        {
          part_code: "BOLT",
          bom_name: "螺栓\\PART-B",
          occurrences: [],
          anchors_mm: [[0, 0, 0], [1, 0, 0]],
        },
      ],
      "positive-z",
    );

    expect(view.callouts[0]?.label).toBe("1 螺栓等×3");
  });

  it("keeps the quantity suffix for repeated single-part anchors", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      [{
        part_code: "TAP",
        bom_name: "抽头片\\PART-A",
        occurrences: [],
        anchors_mm: [[0, 0, 0], [1, 0, 0]],
      }],
      "positive-z",
    );

    expect(view.callouts[0]?.label).toBe("1 抽头片×2");
  });

  it("preserves the cluster number and mixed-count suffix when the name does not fit", () => {
    const parts = Array.from({ length: 10 }, (_, index) => ({
      part_code: `SCREW-${index}`,
      bom_name: `Part ${index}`,
      occurrences: [],
      anchors_mm: [[0, 0, 0] as [number, number, number]],
    }));
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      parts,
      "positive-z",
    );
    const label = view.callouts[0]?.label ?? "";

    expect(view.callouts).toHaveLength(1);
    expect(label.startsWith("1 ")).toBe(true);
    expect(label.endsWith("等×10")).toBe(true);
  });

  it("merges the 25 T01-like shared-target leaders before the normal crossing check", () => {
    const view = planOperationView(
      [{ name: "Housing", bbox: { min: [-500, -500, -500], max: [500, 500, 500] } }],
      { active_parts: [], historical_occurrences: ["Housing"] },
      [800, 600],
      Array.from({ length: 25 }, (_, index) => ({
        part_code: `SCREW-${index}`,
        bom_name: `P${index}`,
        occurrences: [],
        anchors_mm: [[0, 0, 0] as [number, number, number]],
      })),
      "positive-z",
    );

    expect(view.callouts).toHaveLength(1);
    expect(view.callouts[0]?.member_anchors_px).toHaveLength(25);
    expect(view.callouts[0]?.label).toContain("×25");
    expect(countSegmentCrossings(view.callouts)).toBe(0);
  });

  it("preserves each part's largest cluster before filling the 20-callout cap", () => {
    const clusters = [
      ...Array.from({ length: 21 }, (_, index) => ({
        id: `A${index}`,
        count: 1,
        partCounts: new Map([[0, 1]]),
      })),
      { id: "B-small", count: 1, partCounts: new Map([[1, 1]]) },
    ];
    const selected = selectProcessCalloutClusters(clusters, 2, 20);

    expect(selected).toHaveLength(20);
    expect(selected.some(({ id }) => id === "B-small")).toBe(true);
  });

  it("covers each part with its largest cluster before filling by total count", () => {
    const clusters = [
      { id: "A-large", count: 10, partCounts: new Map([[0, 6], [1, 4]]) },
      { id: "C-large", count: 9, partCounts: new Map([[0, 1], [2, 8]]) },
      { id: "B-large", count: 8, partCounts: new Map([[1, 5], [2, 3]]) },
      { id: "A-second", count: 7, partCounts: new Map([[0, 5], [2, 2]]) },
      { id: "C-second", count: 6, partCounts: new Map([[1, 1], [2, 5]]) },
      { id: "A-third", count: 4, partCounts: new Map([[0, 4]]) },
    ];
    const selected = selectProcessCalloutClusters(clusters, 3, 5);

    expect(selected.map(({ id }) => id)).toEqual([
      "A-large", "C-large", "B-large", "A-second", "C-second",
    ]);
  });

  it("does not spend another slot on a part already covered by a mixed cluster", () => {
    const clusters = [
      { id: "mixed", count: 8, partCounts: new Map([[0, 5], [1, 3]]) },
      { id: "next-largest", count: 4, partCounts: new Map([[0, 4]]) },
      { id: "part-1-redundant", count: 3, partCounts: new Map([[1, 3]]) },
    ];
    const selected = selectProcessCalloutClusters(clusters, 2, 2);

    expect(selected.map(({ id }) => id)).toEqual(["mixed", "next-largest"]);
  });

  it("numbers up to 20 occurrence clusters with no crossings", () => {
    const bodies = Array.from({ length: 20 }, (_, index) => ({
      name: `tap-${index + 1}`,
      bbox: {
        min: [(index % 4) * 100, Math.floor(index / 4) * 100, 0] as [number, number, number],
        max: [(index % 4) * 100 + 1, Math.floor(index / 4) * 100 + 1, 1] as [number, number, number],
      },
    }));
    const view = planOperationView(
      bodies,
      { active_parts: [], historical_occurrences: bodies.map((body) => body.name) },
      [800, 600],
      [{ part_code: "TAPS", bom_name: "抽头片", occurrences: bodies.map((body) => body.name) }],
      "positive-z",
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
      "positive-z",
    );

    expect(view.callouts[0]?.label).toMatch(/^1 /);
    expect(Array.from(view.callouts[0]!.label)).toHaveLength(8);
  });
});
