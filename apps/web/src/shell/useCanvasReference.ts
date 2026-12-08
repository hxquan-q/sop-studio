import { useLayoutEffect, useRef, useState } from "react";
import type { SentReferenceVisit } from "../chat/SentReferences";
import { routeHref, selectedProjectId, type Route } from "../lib/route";

type Request = SentReferenceVisit & { stillCurrent: () => boolean; href: string };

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
  const [serial, setSerial] = useState(0);

  function requestReference(visit: SentReferenceVisit, stillCurrent: () => boolean) {
    pending.current = { ...visit, stillCurrent, href: routeHref(visit.destination) };
    // 激活已经打开的页面也要转移焦点，此时没有 hashchange。
    setSerial((value) => value + 1);
  }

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
    const { pageId, operationId } = request.destination;
    const anchors = Array.from(canvas.current?.querySelectorAll<HTMLElement>("[data-canvas-focus]") ?? []);
    const locate = (key: string) => anchors.find((target) => target.dataset.canvasFocus === key);
    const paper = locate(pageId === undefined ? `operation:${operationId}` : `page:${pageId}`);
    const sheetTab = pageId === undefined ? undefined : locate(`sheet:${pageId}`);
    pending.current = null;
    if (sheetTab) showCurrentSheet(sheetTab);
    if (paper && !paper.closest("[hidden]") && paper.checkVisibility?.() !== false) {
      paper.focus({ preventScroll: true });
      if (document.activeElement === paper) {
        paper.scrollIntoView?.({ block: "start", inline: "nearest" });
        return;
      }
    }
    // 窄画布里的检查器可遮住纸面，但同一张表的入口仍在。不关闭任何编辑器。
    sheetTab?.focus({ preventScroll: true });
  }, [route, visible, projectId, serial]);

  return { canvas, requestReference };
}
