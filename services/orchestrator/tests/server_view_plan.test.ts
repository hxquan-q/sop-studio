import { describe, expect, it } from "vitest";
import { createViewRenderPlan } from "../src/server";
import { operationViewCommands, type OperationView } from "../src/op_view";

describe("createViewRenderPlan", () => {
  it("keeps anchor-only process views with callouts", () => {
    const view: OperationView = {
      camera: { target: [0, 0, 0], yaw: 0, pitch: 0, distance: 10 },
      process_only: true,
      highlight: [],
      cutaway: ["Cover"],
      context: ["Housing"],
      callouts: [{
        id: "callout_1",
        label: "1 Screw",
        anchor_px: [400, 300],
        box_rect_px: [8, 283, 160, 317],
        visible: true,
      }],
      active_bboxes_px: [],
    };

    const plan = createViewRenderPlan(
      "assembly.step",
      ["Housing"],
      [800, 600],
      "views/job-1",
      new Map([["T01", view]]),
    );

    expect(plan?.views).toEqual({ T01: view });
    const resumedPlan = JSON.parse(JSON.stringify(plan)) as typeof plan;
    expect(resumedPlan?.views.T01?.cutaway).toEqual(["Cover"]);
    expect(operationViewCommands(resumedPlan!.views.T01!, ["Housing", "Cover"])).toContainEqual({
      command: "browser.visibility",
      params: { items: ["Cover"], visible: false },
    });
  });
});
