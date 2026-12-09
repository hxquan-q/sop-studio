import "@testing-library/jest-dom/vitest";
import { configure } from "@testing-library/react";

// 整个工作台挂载较重，全部测试文件并行时首屏常超过默认的 1 秒。
configure({ asyncUtilTimeout: 5_000 });

// jsdom 没有这两个浏览器接口，侧栏和可拖动分栏要用。
window.matchMedia ??= (query: string) => ({
  matches: false,
  media: query,
  onchange: null,
  addEventListener: () => {},
  removeEventListener: () => {},
  addListener: () => {},
  removeListener: () => {},
  dispatchEvent: () => false,
});

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
