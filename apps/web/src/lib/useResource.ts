import { useCallback, useEffect, useState } from "react";
import { errorText } from "./api";

type Resource<T> =
  | { status: "loading" }
  | { status: "error"; error: string; cause: unknown }
  | { status: "ready"; data: T };

export function useResource<T>(load: (signal: AbortSignal) => Promise<T>) {
  const [result, setResult] = useState<Resource<T>>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    const controller = new AbortController();
    void load(controller.signal).then(
      (data) => {
        if (!controller.signal.aborted) setResult({ status: "ready", data });
      },
      (error: unknown) => {
        if (!controller.signal.aborted) setResult({ status: "error", error: errorText(error), cause: error });
      },
    );
    return () => controller.abort();
  }, [load, attempt]);

  const retry = useCallback(() => {
    setResult({ status: "loading" });
    setAttempt((value) => value + 1);
  }, []);
  /** 重读但保留当前内容，读完再替换，页面不闪、不重新挂载。 */
  const refresh = useCallback(() => setAttempt((value) => value + 1), []);
  return { result, retry, refresh };
}
