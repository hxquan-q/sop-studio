import { useEffect, useState } from "react";
import { ApiError, errorText } from "../lib/api";
import { getChatSettings, onChatSettings } from "../lib/chat";
import type { ChatSettings } from "../model/ChatSettings";
import type { ModelRef } from "../model/ModelRef";

export type SettingsState =
  | { status: "loading" }
  | { status: "off" }
  | { status: "error"; error: string }
  | { status: "ready"; settings: ChatSettings };

/** 对话设置。设置页改了直接换上；回到窗口或换页时重读，不再显示读取中。 */
export function useChatSettings(): SettingsState {
  const [state, setState] = useState<SettingsState>({ status: "loading" });
  useEffect(() => {
    let abort = new AbortController();
    const unsubscribe = onChatSettings((settings) => {
      abort.abort();
      setState({ status: "ready", settings });
    });
    const load = () => {
      abort.abort();
      abort = new AbortController();
      const { signal } = abort;
      getChatSettings(signal).then(
        (settings) => {
          if (!signal.aborted) setState({ status: "ready", settings });
        },
        (e: unknown) => {
          if (signal.aborted) return;
          setState(e instanceof ApiError && e.status === 503 ? { status: "off" } : { status: "error", error: errorText(e) });
        },
      );
    };
    load();
    window.addEventListener("focus", load);
    window.addEventListener("hashchange", load);
    return () => {
      abort.abort();
      unsubscribe();
      window.removeEventListener("focus", load);
      window.removeEventListener("hashchange", load);
    };
  }, []);
  return state;
}

/** 能用的模型：已启用、已保存密钥的服务下的模型。 */
export function usableModels(settings: ChatSettings | undefined) {
  return (settings?.providers ?? []).filter((p) => (p as { enabled?: boolean }).enabled !== false && p.keySet && p.models.length > 0);
}

/** 只检查本机配置的服务、密钥标记和精确模型 ID；不表示已测试远端连接。 */
export function configuredModelSpec(settings: ChatSettings | undefined, model: ModelRef | undefined) {
  return model ? usableModels(settings).find(({ id }) => id === model.providerId)?.models.find(({ id }) => id === model.model) : undefined;
}

/** 新对话用的模型：设置里的默认模型能用就用它，否则用第一个能用的。 */
export function defaultModel(settings: ChatSettings | undefined): ModelRef | undefined {
  const providers = usableModels(settings);
  const preferred = settings?.defaultModel;
  if (preferred && configuredModelSpec(settings, preferred)) return preferred;
  const first = providers[0];
  const spec = first?.models[0];
  return first && spec ? { providerId: first.id, model: spec.id } : undefined;
}
