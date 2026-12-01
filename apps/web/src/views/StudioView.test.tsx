// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { StoredOperationState } from "../lib/api";
import { useWorkbenchStore } from "../store/workbench";
import { CalloutCanvas } from "./StudioView";

vi.mock("react-konva", async () => {
  const React = await import("react");
  const shape = (kind: string) => {
    const Shape = ({ children, ...props }: { children?: unknown; [key: string]: unknown }) =>
      React.createElement(
        "div",
        {
          "data-konva-shape": kind,
          "data-x": props.x == null ? "" : String(props.x),
          "data-y": props.y == null ? "" : String(props.y),
          "data-radius": props.radius == null ? "" : String(props.radius),
        },
        children as never,
      );
    return Shape;
  };
  return {
    Circle: shape("circle"),
    Image: shape("image"),
    Layer: shape("layer"),
    Line: shape("line"),
    Rect: shape("rect"),
    Stage: shape("stage"),
    Text: shape("text"),
  };
});

afterEach(() => {
  cleanup();
  useWorkbenchStore.setState({ job: null, jobId: null });
});

describe("CalloutCanvas", () => {
  it("renders member anchor rings for clustered callouts", () => {
    const operation = {
      slice: { op_code: "A06" },
      candidate: {
        callouts: [{
          id: "cluster_1",
          label: "2 Screw×2",
          anchor_px: [20, 30],
          member_anchors_px: [[18, 30], [22, 30]],
          box_rect_px: [100, 20, 220, 60],
          visible: true,
        }],
        active_bboxes_px: [],
        has_section_cut: false,
      },
      author: "engineer",
      chat: [],
    } as unknown as StoredOperationState;
    useWorkbenchStore.setState({
      job: {
        job_id: "job-callout-member-rings",
        has_backdrop: false,
        operations: [operation],
      } as never,
      jobId: "job-callout-member-rings",
    });

    const { container } = render(<CalloutCanvas opCode="A06" />);
    const circles = [...container.querySelectorAll('[data-konva-shape="circle"]')];

    expect(circles).toHaveLength(3);
    expect(circles.map((circle) => [circle.getAttribute("data-x"), circle.getAttribute("data-y"), circle.getAttribute("data-radius")]))
      .toEqual([["20", "30", "4.5"], ["18", "30", "2.5"], ["22", "30", "2.5"]]);
  });
});
