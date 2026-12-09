import { useLayoutEffect, useRef, useState } from "react";
import type { SentReferenceVisit } from "../chat/SentReferences";
import type { WorkbookLanding } from "../chat/ArtifactCard";
import { routeHref, selectedProjectId, type Route } from "../lib/route";

type Request = {
  projectId: string;
  origin: HTMLAnchorElement;
  stillCurrent: () => boolean;
  href: string;
  anchor: string;
  sheetTab?: string;
  alignAfterLayout?: boolean;
  returnable?: boolean;
};

function showCurrentSheet(tab: HTMLElement) {
  const strip = tab.closest<HTMLElement>('[data-slot="sheet-navigation"]');
  if (!strip) return;
  const item = tab.getBoundingClientRect();
  const area = strip.getBoundingClientRect();
  const left = item.width >= area.width || item.left < area.left ? item.left - area.left
    : item.right > area.right ? item.right - area.right : 0;
  if (left) strip.scrollBy?.({ left, behavior: "instant" });
}

export function useCanvasReference(route: Route, projectId: string | undefined, visible: boolean) {
  const canvas = useRef<HTMLElement>(null);
  const pending = useRef<Request | null>(null);
  const source = useRef<Request | null>(null);
  const returning = useRef<Request | null>(null);
  const [serial, setSerial] = useState(0);

  function requestLanding(request: Request) {
    pending.current = request;
    source.current = null;
    // 激活已经打开的页面也要转移焦点，此时没有 hashchange。
    setSerial((value) => value + 1);
  }

  function requestReference({ projectId, origin, destination }: SentReferenceVisit, stillCurrent: () => boolean) {
    const { pageId, operationId } = destination;
    requestLanding({ projectId, origin, stillCurrent, href: routeHref(destination),
      anchor: pageId === undefined ? `operation:${operationId}` : `page:${pageId}`,
      sheetTab: pageId === undefined ? undefined : `sheet:${pageId}`, returnable: true });
  }

  function requestWorkbook(projectId: string, revision: number, { origin, sha256 }: WorkbookLanding, stillCurrent: () => boolean) {
    requestLanding({ projectId, origin, stillCurrent, href: routeHref({ page: "review", revision }),
      anchor: `workbook:${revision}:${sha256}`, alignAfterLayout: true });
  }

  function sameVisit(request: Request) {
    return request.projectId === projectId && (selectedProjectId() ?? projectId) === request.projectId
      && location.hash === request.href && routeHref(route) === request.href && request.stillCurrent();
  }

  function returnToReference() {
    const request = source.current;
    if (!visible || !request || !sameVisit(request)) return false;
    source.current = null;
    returning.current = request;
    return true;
  }

  useLayoutEffect(() => {
    if (source.current && !sameVisit(source.current)) source.current = null;
    if (visible) return;
    const request = returning.current;
    returning.current = null;
    if (request && sameVisit(request) && request.origin.isConnected && !request.origin.closest("[hidden], [inert]")) {
      request.origin.focus({ preventScroll: true });
    }
  }, [route, projectId, visible]);

  useLayoutEffect(() => {
    const abandon = () => { pending.current = null; };
    const movedFocus = (event: FocusEvent) => {
      if (pending.current && event.target !== pending.current.origin) abandon();
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Tab" || event.key === "Escape") abandon();
    };
    const traversed = () => {
      if (pending.current && location.hash !== pending.current.href) abandon();
    };
    window.addEventListener("pointerdown", abandon, true);
    window.addEventListener("focusin", movedFocus);
    window.addEventListener("keydown", key, true);
    window.addEventListener("popstate", traversed);
    return () => {
      window.removeEventListener("pointerdown", abandon, true);
      window.removeEventListener("focusin", movedFocus);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("popstate", traversed);
    };
  }, []);

  useLayoutEffect(() => {
    const request = pending.current;
    if (!request) return;
    if (!request.stillCurrent() || !request.origin.isConnected || location.hash !== request.href ||
        (selectedProjectId() ?? projectId) !== request.projectId) {
      pending.current = null;
      return;
    }
    if (!visible || projectId !== request.projectId || routeHref(route) !== request.href) return;
    const anchors = Array.from(canvas.current?.querySelectorAll<HTMLElement>("[data-canvas-focus]") ?? []);
    const locate = (key: string) => anchors.find((target) => target.dataset.canvasFocus === key);
    const anchor = locate(request.anchor);
    const sheetTab = request.sheetTab === undefined ? undefined : locate(request.sheetTab);
    pending.current = null;
    if (request.returnable && (anchor || sheetTab)) source.current = request;
    if (sheetTab) showCurrentSheet(sheetTab);
    if (anchor && !anchor.closest("[hidden]") && anchor.checkVisibility?.() !== false) {
      anchor.focus({ preventScroll: true });
      if (document.activeElement === anchor) {
        if (request.alignAfterLayout) {
          // 手机先展开画布再确定工作簿尺寸。只滚动画布，不能把已获焦的修订头卷出视口。
          window.requestAnimationFrame(() => {
            if (document.activeElement !== anchor || location.hash !== request.href || !request.stillCurrent()) return;
            const scroller = anchor.closest("main");
            if (!scroller) return;
            const area = scroller.getBoundingClientRect();
            const top = anchor.getBoundingClientRect().top - area.top;
            if (top < 0 || top > area.height - 48) scroller.scrollTo?.({ top: scroller.scrollTop + top - 8, behavior: "instant" });
          });
        } else anchor.scrollIntoView?.({ block: "start", inline: "nearest" });
        return;
      }
    }
    // 窄画布里的检查器可遮住纸面，但同一张表的入口仍在。不关闭任何编辑器。
    sheetTab?.focus({ preventScroll: true });
  }, [route, visible, projectId, serial]);

  return { canvas, requestReference, requestWorkbook, returnToReference };
}
