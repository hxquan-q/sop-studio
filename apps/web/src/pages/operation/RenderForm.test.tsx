import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IngestRecord } from "../../model/IngestRecord";
import type { Page } from "../../model/Page";
import type { ViewOrder } from "../../model/ViewOrder";
import { pickedFocus, RenderForm } from "./RenderForm";

type Groups = Parameters<typeof pickedFocus>[0];

afterEach(cleanup);

const page = { id: "OP1", materials: [], panels: [], header: { operationName: "装配" } } as unknown as Page;
const ingest = { bom: [], matches: { lines: [] } } as unknown as IngestRecord;

describe("用当前视角出图", () => {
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

it("按图纸页显示图位占用，能替换续页分格或把图放到新图纸", async () => {
  const start = vi.fn(async (_order: ViewOrder) => {});
  const close = vi.fn();
  const panels = ["Panel_OP1_0", "Panel_OP1_1p2_1of2"].map(id => ({
    id, viewId: id, image: `${id}.png`, rect: { x: 0, y: 0, cx: 20, cy: 30 },
  }));
  render(<RenderForm page={{ ...page, panels }} ingest={ingest} slots={["左", "右"]} start={start} close={close} />);
  const paper = screen.getByLabelText("图纸页");
  const slot = () => screen.getByLabelText("工作表图位");
  const submit = () => fireEvent.click(screen.getByRole("button", { name: "开始出图" }));
  expect(paper).toHaveValue("1");
  expect(slot()).toHaveValue("1");
  expect(within(slot()).getByRole("option", { name: "图位 1 · 左（替换）" })).toBeInTheDocument();
  submit();
  await waitFor(() => expect(close).toHaveBeenCalledTimes(1));
  expect(start.mock.calls[0]?.[0]).not.toHaveProperty("figurePage");

  fireEvent.change(paper, { target: { value: "2" } });
  expect(slot()).toHaveValue("0");
  expect(within(slot()).getByRole("option", { name: "图位 2 · 右（替换）" })).toBeInTheDocument();
  fireEvent.change(slot(), { target: { value: "1" } });
  submit();
  await waitFor(() => expect(close).toHaveBeenCalledTimes(2));
  expect(start.mock.calls[1]?.[0]).toMatchObject({ figurePage: 2, slot: 1 });

  expect(within(paper).getByRole("option", { name: "新增第 3 张" })).toHaveValue("3");
  fireEvent.change(paper, { target: { value: "3" } });
  expect(slot()).toHaveValue("0");
  expect(within(slot()).queryByRole("option", { name: /替换/ })).not.toBeInTheDocument();
  submit();
  await waitFor(() => expect(close).toHaveBeenCalledTimes(3));
  expect(start.mock.calls[2]?.[0]).toMatchObject({ figurePage: 3, slot: 0 });
});

it("删除中间图纸后保留已有页号，新增页使用最大页号加一", () => {
  const panels = [{ id: "Panel_OP1_0p3_0of2", viewId: "view", image: "third.png", rect: { x: 0, y: 0, cx: 20, cy: 30 } }];
  render(<RenderForm page={{ ...page, panels }} ingest={ingest} slots={["左", "右"]} start={vi.fn()} close={() => {}} />);
  const paper = screen.getByLabelText("图纸页");
  expect(within(paper).getAllByRole("option").map(option => option.getAttribute("value"))).toEqual(["1", "3", "4"]);
  fireEvent.change(paper, { target: { value: "3" } });
  expect(within(screen.getByLabelText("工作表图位")).getByRole("option", { name: "图位 1 · 左（替换）" })).toBeInTheDocument();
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
