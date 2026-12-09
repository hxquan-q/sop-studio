import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useCanvasReference } from "./useCanvasReference";
import type { Route } from "../lib/route";

const destination = { page: "operation", operationId: "op", pageId: "second" } as const;
const route = { page: "project" } as const;
const href = "/?project=one#/operation/op/second";

function Harness({ shown = route, visible = true, projectId = "one", stillCurrent = () => true, withTarget = true, paperHidden = false }: {
  shown?: Route; visible?: boolean; projectId?: string; stillCurrent?: () => boolean; withTarget?: boolean; paperHidden?: boolean;
}) {
  const { canvas, requestReference, returnToReference } = useCanvasReference(shown, projectId, visible);
  return <>
    <a href={href} onClick={(event) => {
      event.preventDefault();
      window.history.replaceState(null, "", href);
      requestReference({ origin: event.currentTarget, projectId: "one", destination }, stillCurrent);
    }}>打开引用</a>
    <button>留在对话</button>
    <button onClick={returnToReference}>只看 Agent</button>
    <section ref={canvas} hidden={!visible}>
      <article tabIndex={-1} aria-label="同名首页" data-canvas-focus="page:first" />
      {withTarget && <>
        <nav data-slot="sheet-navigation" aria-label="工作表">
          <a href={href} aria-current="page" data-canvas-focus="sheet:second">续页</a>
        </nav>
        <article hidden={paperHidden} tabIndex={-1} aria-label="确切续页" data-canvas-focus="page:second" />
      </>}
    </section>
  </>;
}

beforeEach(() => window.history.replaceState(null, "", "/?project=one#/project"));
afterEach(() => { cleanup(); window.history.replaceState(null, "", "/"); vi.restoreAllMocks(); });

it("仅接到显式引用且画布显示正确页面后聚焦；重复激活同一地址也生效", () => {
  const scrolled = vi.fn();
  const { rerender } = render(<Harness visible={false} />);
  const origin = screen.getByRole("link", { name: "打开引用" });
  origin.focus();
  fireEvent.click(origin);
  expect(origin).toHaveFocus();
  rerender(<Harness shown={destination} visible={false} />);
  expect(origin).toHaveFocus();
  Object.defineProperty(screen.getByLabelText("确切续页"), "scrollIntoView", { value: scrolled });
  rerender(<Harness shown={destination} />);
  expect(screen.getByLabelText("确切续页")).toHaveFocus();
  expect(scrolled).toHaveBeenCalledTimes(1);
  origin.focus();
  fireEvent.click(origin);
  expect(screen.getByLabelText("确切续页")).toHaveFocus();
  expect(scrolled).toHaveBeenCalledTimes(2);
});

it.each(["focus", "Back", "project", "conversation", "pointer", "Tab"] as const)("若用户已改为 %s，则不会在内容加载后抢焦点", (change) => {
  let current = true;
  const { rerender } = render(<Harness stillCurrent={() => current} />);
  const origin = screen.getByRole("link", { name: "打开引用" });
  const stay = screen.getByRole("button", { name: "留在对话" });
  origin.focus();
  fireEvent.click(origin);
  if (change === "focus") stay.focus();
  if (change === "pointer") fireEvent.pointerDown(stay);
  if (change === "Tab") fireEvent.keyDown(origin, { key: "Tab" });
  if (change === "Back") {
    window.history.replaceState(null, "", "/?project=one#/project");
    fireEvent.popState(window);
  }
  if (change === "project") window.history.replaceState(null, "", "/?project=two#/operation/op/second");
  if (change === "conversation") current = false;
  rerender(<Harness shown={destination} projectId={change === "project" ? "two" : "one"} />);
  expect(change === "focus" ? stay : origin).toHaveFocus();
});

it("没有显式引用，或所指续页不再存在，均不跳到相似对象", () => {
  const { rerender } = render(<Harness shown={destination} withTarget={false} />);
  const stay = screen.getByRole("button", { name: "留在对话" });
  stay.focus();
  expect(stay).toHaveFocus();
  const origin = screen.getByRole("link", { name: "打开引用" });
  origin.focus();
  fireEvent.click(origin);
  rerender(<Harness shown={destination} />);
  expect(origin).toHaveFocus();
});

it("纸面被检查器遮住时只聚焦确切当前页，并仅横向滚动工作表条", () => {
  const { rerender } = render(<Harness paperHidden />);
  const origin = screen.getByRole("link", { name: "打开引用" });
  const strip = screen.getByRole("navigation", { name: "工作表" });
  const sheet = screen.getByRole("link", { name: "续页" });
  const scrolled = vi.fn();
  Object.defineProperty(strip, "scrollBy", { value: scrolled });
  vi.spyOn(strip, "getBoundingClientRect").mockReturnValue({ left: 20, right: 300, width: 280 } as DOMRect);
  vi.spyOn(sheet, "getBoundingClientRect").mockReturnValue({ left: 420, right: 500, width: 80 } as DOMRect);
  origin.focus();
  fireEvent.click(origin);
  rerender(<Harness shown={destination} paperHidden />);
  expect(sheet).toHaveFocus();
  expect(scrolled).toHaveBeenCalledExactlyOnceWith({ left: 200, behavior: "instant" });
});

it("工作簿只聚焦项目和文件摘要都匹配的修订，同号不同摘要不代替", () => {
  const exactDigest = "a".repeat(64);
  const route = { page: "review", revision: 2 } as const;
  function Workbook({ digest }: { digest: string }) {
    const { canvas, requestWorkbook } = useCanvasReference(route, "one", true);
    return <><a href="/?project=one#/review/2" onClick={(event) => {
      event.preventDefault();
      window.history.replaceState(null, "", "/?project=one#/review/2");
      requestWorkbook("one", 2, { origin: event.currentTarget, sha256: exactDigest }, () => true);
    }}>查看归档</a>
    <section ref={canvas}>
      <section tabIndex={-1} aria-label="当前修订 R2" data-canvas-focus={`workbook:2:${digest}`} />
    </section></>;
  }
  const { rerender } = render(<Workbook digest={"b".repeat(64)} />);
  const opener = screen.getByRole("link", { name: "查看归档" });
  opener.focus();
  fireEvent.click(opener);
  expect(opener).toHaveFocus();
  rerender(<Workbook digest={exactDigest} />);
  expect(opener).toHaveFocus();
  fireEvent.click(opener);
  expect(screen.getByRole("region", { name: "当前修订 R2" })).toHaveFocus();
});

it.each(["active", "changed conversation", "changed project"] as const)(
  "仅在主动返回同一工作会话时恢复精确引用焦点：%s", (scope) => {
    let same = true;
    const stillCurrent = () => same;
    const { rerender } = render(<Harness stillCurrent={stillCurrent} />);
    const origin = screen.getByRole("link", { name: "打开引用" });
    const back = screen.getByRole("button", { name: "只看 Agent" });
    origin.focus();
    fireEvent.click(origin);
    rerender(<Harness shown={destination} stillCurrent={stillCurrent} />);
    expect(screen.getByLabelText("确切续页")).toHaveFocus();

    back.focus();
    fireEvent.click(back);
    if (scope === "changed conversation") same = false;
    if (scope === "changed project") window.history.replaceState(null, "", href.replace("one", "two"));
    rerender(<Harness shown={destination} visible={false} stillCurrent={stillCurrent}
      projectId={scope === "changed project" ? "two" : "one"} />);
    expect(scope === "active" ? origin : back).toHaveFocus();
  },
);
