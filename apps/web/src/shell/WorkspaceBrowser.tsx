import { ExternalLink, Globe, RefreshCw } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Empty, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

/** 只接受带协议名的绝对 http/https 地址；其他 scheme 一律不进入 iframe。 */
export function parseBrowserUrl(value: string): string | undefined {
  const trimmed = value.trim();
  if (!/^https?:\/\//i.test(trimmed)) return undefined;
  let url: URL;
  try {
    url = new URL(trimmed);
  } catch {
    return undefined;
  }
  if ((url.protocol !== "http:" && url.protocol !== "https:") || !url.hostname) return undefined;
  return url.href;
}

/** 右侧面板里的受限网页视图：没有同源、脚本、表单或弹窗权限。 */
export function WorkspaceBrowser() {
  const [draft, setDraft] = useState("");
  const [url, setUrl] = useState<string>();
  const [error, setError] = useState("");
  const [refreshKey, setRefreshKey] = useState(0);

  function open(event: FormEvent) {
    event.preventDefault();
    const next = parseBrowserUrl(draft);
    if (!next) {
      setError(draft.trim() ? "只支持以 http:// 或 https:// 开头的绝对地址" : "请输入 http:// 或 https:// 开头的绝对地址");
      return;
    }
    setError("");
    setDraft(next);
    setUrl(next);
    setRefreshKey((key) => key + 1);
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      <form onSubmit={open} className="flex shrink-0 items-center gap-1.5 border-b border-border p-2">
        <Input aria-label="网页地址" aria-invalid={error ? true : undefined} aria-describedby={error ? "workspace-browser-error" : undefined}
          inputMode="url" autoComplete="url" spellCheck={false} placeholder="https://" value={draft}
          onChange={(event) => { setDraft(event.currentTarget.value); if (error) setError(""); }}
          className="min-w-0 flex-1 font-mono text-xs" />
        <Button type="submit" size="sm">打开</Button>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" size="icon-sm" variant="ghost" aria-label="刷新" disabled={!url}
              onClick={() => setRefreshKey((key) => key + 1)}><RefreshCw /></Button>
          </TooltipTrigger>
          <TooltipContent>刷新</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger asChild>
            {url ? (
              <Button type="button" size="icon-sm" variant="ghost" aria-label="外部打开" asChild>
                <a href={url} target="_blank" rel="noopener noreferrer"><ExternalLink /></a>
              </Button>
            ) : (
              <Button type="button" size="icon-sm" variant="ghost" aria-label="外部打开" disabled><ExternalLink /></Button>
            )}
          </TooltipTrigger>
          <TooltipContent>外部打开</TooltipContent>
        </Tooltip>
      </form>
      {error && <p id="workspace-browser-error" role="alert" className="shrink-0 border-b border-border px-3 py-1.5 text-xs text-destructive">{error}</p>}
      <div className="flex min-h-0 flex-1 flex-col">
        {url ? (
          <iframe key={refreshKey} title="网页预览" src={url} sandbox="" referrerPolicy="no-referrer"
            className="h-full min-h-0 w-full flex-1 border-0 bg-background" />
        ) : (
          <div className="flex min-h-0 flex-1 items-center justify-center p-6">
            <Empty className="border-0">
              <EmptyHeader>
                <EmptyMedia variant="icon"><Globe /></EmptyMedia>
                <EmptyTitle>尚未打开网页</EmptyTitle>
              </EmptyHeader>
            </Empty>
          </div>
        )}
      </div>
    </div>
  );
}
