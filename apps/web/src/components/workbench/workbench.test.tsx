import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Button } from "@/components/ui/button";
import { WorkbenchPageHeader, WorkbenchSection, WorkbenchState, WorkbenchStatus } from "./index";

afterEach(cleanup);

it("页面名不含修订状态或动作；页头的原按钮仍可操作", () => {
  const onOpen = vi.fn();
  render(
    <WorkbenchPageHeader title="工作簿" meta={<WorkbenchStatus tone="review">待复审</WorkbenchStatus>}
      actions={<Button onClick={onOpen}>打开工作簿</Button>} />,
  );
  expect(screen.getByRole("heading", { level: 1, name: "工作簿" })).toBeInTheDocument();
  expect(screen.getByText("待复审")).toBeVisible();
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "打开工作簿" }));
  expect(onOpen).toHaveBeenCalledOnce();
});

it("分区用对应的标题命名，子分区保留标题层级", () => {
  render(
    <WorkbenchSection title="受控资料" meta="2 份">
      <WorkbenchSection title="BOM" variant="plain" headingLevel={3}>物料清单</WorkbenchSection>
    </WorkbenchSection>,
  );
  const outer = screen.getByRole("region", { name: "受控资料" });
  const inner = within(outer).getByRole("region", { name: "BOM" });
  expect(within(outer).getByRole("heading", { level: 2, name: "受控资料" }).id).toBe(outer.getAttribute("aria-labelledby"));
  expect(within(inner).getByRole("heading", { level: 3, name: "BOM" }).id).toBe(inner.getAttribute("aria-labelledby"));
  expect(within(inner).getByText("物料清单")).toBeVisible();
});

it("加载、失败和无内容分别播报；重试动作不被读成警报正文", () => {
  const retry = vi.fn();
  const { rerender } = render(<WorkbenchState kind="loading" title="正在读取" />);
  expect(screen.getByRole("status")).toHaveTextContent("正在读取");
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();

  rerender(<WorkbenchState kind="error" title="读取失败" description="文件已移动" actions={<Button onClick={retry}>重试</Button>} />);
  const alert = screen.getByRole("alert");
  expect(alert).toHaveTextContent("文件已移动");
  expect(within(alert).queryByRole("button")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "重试" }));
  expect(retry).toHaveBeenCalledOnce();

  rerender(<WorkbenchState kind="empty" title="尚未导入工作簿" />);
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(screen.getByText("尚未导入工作簿")).toBeVisible();
});
