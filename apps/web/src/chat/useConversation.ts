import { useCallback, useEffect, useMemo, useState } from "react";
import { ApiError, errorText } from "../lib/api";
import { announceWrites, getConversation, subscribe } from "../lib/chat";
import type { ChatEvent } from "../model/ChatEvent";
import type { ConversationView } from "../model/ConversationView";
import { replay } from "./replay";

/** 事件流一次补发很多条时攒一下再渲染，免得每条都重放一遍整段历史。 */
const BATCH_MS = 32;

/** 编审页/工作区要重读的页：撤回、出图、生成修订或轮次边界返回空表示重读项目；没有变更返回 `undefined`。 */
function writtenPages(batch: readonly ChatEvent[]): string[] | undefined {
  const pages = new Set<string>();
  let touched = false;
  for (const { body } of batch) {
    if (
      body.kind === "reverted" ||
      body.kind === "artifact" ||
      body.kind === "toolResult" ||
      body.kind === "turnStarted"
    ) {
      return [];
    }
    if (body.kind === "write") pages.add(body.write.pageId);
    else if (body.kind === "turnFinished") {
      if (body.pages.length === 0) return [];
      body.pages.forEach((p) => pages.add(p));
    } else continue;
    touched = true;
  }
  return touched ? [...pages] : undefined;
}

/** 打开一个对话：读出对话和轮次，订阅事件流并重放成对话历史。写入、撤回和一轮结束时通知工作区重读。 */
export function useConversation(cid: string | undefined) {
  const [view, setView] = useState<ConversationView>();
  const [events, setEvents] = useState<ChatEvent[]>([]);
  const [error, setError] = useState("");
  const [transport, setTransport] = useState<"connected" | "reconnecting">("connected");
  const [missing, setMissing] = useState(false);
  const [attempt, setAttempt] = useState(0);

  const reload = useCallback(() => setAttempt((n) => n + 1), []);

  useEffect(() => {
    setEvents([]);
    setError("");
    setTransport("connected");
    setMissing(false);
    setView(undefined);
    if (!cid) return;
    const abort = new AbortController();
    getConversation(cid, abort.signal).then((value) => { if (!abort.signal.aborted) setView(value); }, (e: unknown) => {
      if (abort.signal.aborted) return;
      if (e instanceof ApiError && e.status === 404) setMissing(true);
      else setError(errorText(e));
    });
    let pending: ChatEvent[] = [];
    let timer: ReturnType<typeof setTimeout> | undefined;
    let hydrated = false;
    const flush = () => {
      timer = undefined;
      const batch = pending;
      pending = [];
      setEvents((list) => {
        const after = list.at(-1)?.seq ?? 0;
        const fresh = batch.filter((e) => e.seq > after);
        return fresh.length ? [...list, ...fresh] : list;
      });
      if (hydrated) {
        const pages = writtenPages(batch);
        if (pages) announceWrites(pages);
      } else {
        hydrated = true;
      }
      // 标题在第一轮里改，轮次的开始和结束也要从对话本身读。
      if (batch.some((e) => e.body.kind === "turnStarted" || e.body.kind === "turnFinished" || e.body.kind === "artifact")) {
        getConversation(cid, abort.signal).then((value) => { if (!abort.signal.aborted) setView(value); }, () => undefined);
      }
    };
    const close = subscribe(cid, 0, (event) => {
      if (event.conversationId !== cid) return;
      pending.push(event);
      timer ??= setTimeout(flush, BATCH_MS);
    }, () => setError("和 Studio 的连接断了"), setTransport);
    return () => {
      abort.abort();
      close();
      if (timer) clearTimeout(timer);
    };
  }, [cid, attempt]);

  const state = useMemo(() => replay(events.filter((event) => event.conversationId === cid)), [events, cid]);
  return { view: view?.conversation.id === cid ? view : undefined, state, error, transport, missing, reload };
}
