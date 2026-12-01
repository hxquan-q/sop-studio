import { describe, expect, it } from "vitest";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { cleanupSupersededStationRenderFiles, copyPreservedStationRender, createViewRenderPlan } from "../src/server";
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

describe("cleanupSupersededStationRenderFiles", () => {
  it("deletes only unreferenced PNG and script files inside the job render directory", async () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), "sop-view-render-cleanup-"));
    try {
      const renderDir = path.join(root, "views", "job-1");
      fs.mkdirSync(renderDir, { recursive: true });
      const previousPng = path.join(renderDir, "old.png");
      const scriptJson = `${previousPng}.script.json`;
      const newPng = path.join(renderDir, "new.png");
      const outsidePng = path.join(root, "outside.png");
      for (const file of [previousPng, scriptJson, newPng, outsidePng]) fs.writeFileSync(file, "render");
      const job: { view_pngs: Record<string, string>; views: Map<string, Promise<string>> } = {
        view_pngs: { A06: newPng, T01: previousPng },
        views: new Map<string, Promise<string>>(),
      };

      await cleanupSupersededStationRenderFiles(job, "A06", previousPng, newPng, renderDir);
      expect(fs.existsSync(previousPng)).toBe(true);
      expect(fs.existsSync(scriptJson)).toBe(true);

      delete job.view_pngs.T01;
      job.views.set("T01", Promise.resolve(previousPng));
      await cleanupSupersededStationRenderFiles(job, "A06", previousPng, newPng, renderDir);
      expect(fs.existsSync(previousPng)).toBe(true);

      job.views.clear();
      await cleanupSupersededStationRenderFiles(job, "A06", previousPng, newPng, renderDir);
      expect(fs.existsSync(previousPng)).toBe(false);
      expect(fs.existsSync(scriptJson)).toBe(false);
      expect(fs.existsSync(newPng)).toBe(true);

      await cleanupSupersededStationRenderFiles(job, "A06", previousPng, newPng, renderDir);
      await cleanupSupersededStationRenderFiles(job, "A06", outsidePng, newPng, renderDir);
      expect(fs.existsSync(outsidePng)).toBe(true);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("copyPreservedStationRender", () => {
  it("copies the PNG and script into the revised job view directory", () => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), "sop-preserved-render-"));
    try {
      const baselineDir = path.join(root, "views", "job-baseline");
      fs.mkdirSync(baselineDir, { recursive: true });
      const savedView = path.join(baselineDir, "a06.png");
      fs.writeFileSync(savedView, "png");
      fs.writeFileSync(`${savedView}.script.json`, "{}");
      const destDir = path.join(root, "views", "job-revised");

      const copyPath = copyPreservedStationRender(savedView, "A06", destDir);

      expect(copyPath).toBe(path.join(destDir, "preserved-A06-a06.png"));
      expect(fs.readFileSync(copyPath!, "utf8")).toBe("png");
      expect(fs.existsSync(`${copyPath}.script.json`)).toBe(true);
      fs.rmSync(savedView);
      fs.rmSync(`${savedView}.script.json`);
      expect(fs.existsSync(copyPath!)).toBe(true);
      expect(copyPreservedStationRender(savedView, "A06", destDir)).toBeUndefined();
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });
});
