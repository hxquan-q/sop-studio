import { useLayoutEffect, useRef, useState } from "react";
import type { SentReferenceVisit } from "../chat/SentReferences";
import { routeHref, selectedProjectId, type Route } from "../lib/route";

type Request = SentReferenceVisit & { stillCurrent: () => boolean; href: string };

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
    const key = pageId === undefined ? `operation:${operationId}` : `page:${pageId}`;
    const element = Array.from(canvas.current?.querySelectorAll<HTMLElement>("[data-canvas-focus]") ?? [])
      .find((target) => target.dataset.canvasFocus === key);
    pending.current = null;
    element?.focus({ preventScroll: true });
    if (element && document.activeElement === element) element.scrollIntoView?.({ block: "start", inline: "nearest" });
  }, [route, visible, projectId, serial]);

  return { canvas, requestReference };
}
