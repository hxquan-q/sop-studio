import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Page } from "../../model/Page";
import type { ViewOrder } from "../../model/ViewOrder";
import { pickedFocus, RenderForm } from "./RenderForm";

type Groups = Parameters<typeof pickedFocus>[0];

afterEach(cleanup);

describe("用当前视角出图", () => {
  const page = { id: "OP1", materials: [], panels: [], header: { operationName: "装配" } } as unknown as Page;
  const ingest = { bom: [], matches: { lines: [] } } as unknown as IngestRecord;

  it("勾选后只出正面图，并带上预览的观察方向", async () => {
    const start = vi.fn(async (_order: ViewOrder) => {});
    render(<RenderForm page={page} ingest={ingest} slots={["左", "右"]} start={start} close={() => {}}
      currentView={() => [0, 0.6, -0.8]} />);
    fireEvent.change(screen.getByLabelText("观察方向"), { target: { value: "back" } });
    fireEvent.click(screen.getByLabelText("用当前视角"));
    expect(screen.getByLabelText("观察方向")).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "开始出图" }));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(start.mock.calls[0]?.[0]).toMatchObject({ side: "front", viewDirection: [0, 0.6, -0.8] });
  });

  it("没有载入三维模型时不提供，也不带观察方向", async () => {
    const start = vi.fn(async (_order: ViewOrder) => {});
    render(<RenderForm page={page} ingest={ingest} slots={["左"]} start={start} close={() => {}} />);
    expect(screen.queryByLabelText("用当前视角")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "开始出图" }));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(start.mock.calls[0]?.[0].viewDirection).toBeUndefined();
  });

  it("已选视角失效时等待重新选择，取消后才按原侧别出图", async () => {
    const start = vi.fn(async (_order: ViewOrder) => {});
    const props = { page, ingest, slots: ["左"], start, close: () => {} };
    const { rerender } = render(<RenderForm {...props} currentView={() => [1, 0, 0]} />);
    fireEvent.change(screen.getByLabelText("观察方向"), { target: { value: "back" } });
    fireEvent.click(screen.getByLabelText("用当前视角"));
    rerender(<RenderForm {...props} />);
    fireEvent.click(screen.getByRole("button", { name: "开始出图" }));
    expect(screen.getByRole("alert")).toHaveTextContent("三维预览已变更");
    expect(start).not.toHaveBeenCalled();
    fireEvent.click(screen.getByLabelText("用当前视角"));
    fireEvent.click(screen.getByRole("button", { name: "开始出图" }));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(start.mock.calls[0]?.[0].side).toBe("back");
    expect(start.mock.calls[0]?.[0].viewDirection).toBeUndefined();
  });
});

const groups = [
  { row: 3, candidates: [{ occurrenceId: "2/16" }, { occurrenceId: "2/16/22" }] },
  { row: 5, candidates: [{ occurrenceId: "2/7" }] },
] as unknown as Groups;

describe("拾取结果换成焦点选项", () => {
  it("实例本身是候选时直接用它", () => {
    expect(pickedFocus(groups, "2/7")).toBe("5:2/7");
    expect(pickedFocus(groups, "2/16/22")).toBe("3:2/16/22");
  });

  it("否则用包含它的最深一级候选", () => {
    expect(pickedFocus(groups, "2/16/22/4")).toBe("3:2/16/22");
    expect(pickedFocus(groups, "2/16/3")).toBe("3:2/16");
  });

  it("编号只按整段比较，不属于本工序用料时为空", () => {
    expect(pickedFocus(groups, "2/160")).toBeUndefined();
    expect(pickedFocus(groups, "2")).toBeUndefined();
    expect(pickedFocus(groups, "3/7")).toBeUndefined();
  });
});
