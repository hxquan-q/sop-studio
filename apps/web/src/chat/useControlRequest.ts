import { useRef, useState } from "react";

export type ControlPhase = "idle" | "requesting" | "accepted" | "rejected";
type RequestState = { key: string; phase: Exclude<ControlPhase, "idle"> };

export function controlPending(phase: ControlPhase) {
  return phase === "requesting" || phase === "accepted";
}

/** 服务端接受请求不代表作业已终止；只在该标识收到终态后清理等待状态。 */
export function useControlRequest(key?: string) {
  const [snapshot, setSnapshot] = useState<RequestState>();
  const requestState = useRef<RequestState>(undefined);
  const activeKey = useRef(key);
  activeKey.current = key;

  function update(next: RequestState) {
    requestState.current = next;
    setSnapshot(next);
  }

  async function request(action: () => Promise<unknown>) {
    const current = requestState.current;
    if (!key || activeKey.current !== key || (current?.key === key && controlPending(current.phase))) return;
    update({ key, phase: "requesting" });
    try {
      await action();
      if (activeKey.current === key) update({ key, phase: "accepted" });
    } catch {
      if (activeKey.current === key) update({ key, phase: "rejected" });
    }
  }

  const phase: ControlPhase = snapshot && snapshot.key === key ? snapshot.phase : "idle";
  return { phase, request };
}
