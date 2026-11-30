// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { StationViewCallouts } from "./station-view-callouts";

afterEach(cleanup);

describe("StationViewCallouts", () => {
  it("overlays visible numbered rings, leaders, and label boxes in backdrop coordinates", () => {
    const { container } = render(
      <StationViewCallouts
        src="view.png"
        alt="A06 工位视图"
        callouts={[
          {
            id: "callout_1",
            label: "1 抽头片",
            anchor_px: [20, 30],
            member_anchors_px: [[18, 30], [22, 30]],
            box_rect_px: [100, 20, 220, 60],
            visible: true,
          },
          {
            id: "callout_2",
            label: "2 隐藏标注",
            anchor_px: [40, 50],
            box_rect_px: [250, 20, 370, 60],
            visible: false,
          },
        ]}
      />,
    );

    const svg = screen.getByRole("img", { name: "工位标注" });
    expect(svg.getAttribute("viewBox")).toBe("0 0 720 560");
    expect(screen.getByText("1 抽头片")).toBeTruthy();
    expect(screen.queryByText("2 隐藏标注")).toBeNull();
    expect(container.querySelector("line")?.getAttribute("x1")).toBe("20");
    expect(container.querySelector("circle")?.getAttribute("cx")).toBe("20");
    expect(container.querySelectorAll("circle[data-member-anchor='true']")).toHaveLength(2);
    expect(container.querySelector("rect")?.getAttribute("x")).toBe("100");
  });
});
