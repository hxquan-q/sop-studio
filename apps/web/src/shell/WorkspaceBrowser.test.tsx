import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { parseBrowserUrl, WorkspaceBrowser } from "./WorkspaceBrowser";

afterEach(cleanup);

function mount() {
  return render(<TooltipProvider><WorkspaceBrowser /></TooltipProvider>);
}

it.each([
  "javascript:alert(1)",
  "JAVASCRIPT:alert(1)",
  "file:///C:/secret.txt",
  "data:text/html,<h1>x</h1>",
  "vbscript:msgbox(1)",
  "//example.com/page",
  "/relative/path",
  "example.com",
  "http://",
  "",
])("rejects unsafe or non-absolute address %s", (value) => {
  expect(parseBrowserUrl(value)).toBeUndefined();
  mount();
  fireEvent.change(screen.getByRole("textbox", { name: "网页地址" }), { target: { value } });
  fireEvent.click(screen.getByRole("button", { name: "打开" }));
  expect(screen.getByRole("alert")).toBeVisible();
  expect(screen.queryByTitle("网页预览")).not.toBeInTheDocument();
  cleanup();
});

it("loads an absolute https address in a sandboxed iframe without local privileges", () => {
  mount();
  const input = screen.getByRole("textbox", { name: "网页地址" });
  fireEvent.change(input, { target: { value: "  https://example.com/docs?q=1  " } });
  fireEvent.click(screen.getByRole("button", { name: "打开" }));
  const frame = screen.getByTitle("网页预览") as HTMLIFrameElement;
  expect(frame).toHaveAttribute("src", "https://example.com/docs?q=1");
  expect(frame.getAttribute("sandbox")).toBe("");
  expect(frame).not.toHaveAttribute("allow");
  expect(frame).toHaveAttribute("referrerpolicy", "no-referrer");
  expect(input).toHaveValue("https://example.com/docs?q=1");
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();

  const external = screen.getByRole("link", { name: "外部打开" });
  expect(external).toHaveAttribute("href", "https://example.com/docs?q=1");
  expect(external).toHaveAttribute("target", "_blank");
  expect(external).toHaveAttribute("rel", "noopener noreferrer");

  const refreshed = screen.getByTitle("网页预览");
  fireEvent.click(screen.getByRole("button", { name: "刷新" }));
  const next = screen.getByTitle("网页预览") as HTMLIFrameElement;
  expect(next).not.toBe(refreshed);
  expect(next).toHaveAttribute("src", "https://example.com/docs?q=1");
});

it("keeps the current page when a later address uses a forbidden scheme", () => {
  mount();
  const input = screen.getByRole("textbox", { name: "网页地址" });
  fireEvent.change(input, { target: { value: "http://127.0.0.1:8080/view" } });
  fireEvent.click(screen.getByRole("button", { name: "打开" }));
  const frame = screen.getByTitle("网页预览");

  fireEvent.change(input, { target: { value: "javascript:alert(1)" } });
  fireEvent.click(screen.getByRole("button", { name: "打开" }));
  expect(screen.getByRole("alert")).toHaveTextContent("只支持以 http:// 或 https:// 开头的绝对地址");
  expect(screen.getByTitle("网页预览")).toBe(frame);
  expect(frame).toHaveAttribute("src", "http://127.0.0.1:8080/view");

  fireEvent.click(screen.getByRole("button", { name: "刷新" }));
  expect(screen.getByTitle("网页预览")).not.toBe(frame);
  expect(screen.getByTitle("网页预览")).toHaveAttribute("src", "http://127.0.0.1:8080/view");
});
