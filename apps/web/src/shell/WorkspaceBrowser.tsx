import { ArrowLeft, ArrowRight, ExternalLink, Globe, RefreshCw, X } from "lucide-react";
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
  const [history, setHistory] = useState<string[]>([]);
  const [index, setIndex] = useState(-1);
  const [recent, setRecent] = useState<string[]>([]);

  function show(next: string) {
    setError("");
    setDraft(next);
    setUrl(next);
    setRefreshKey((key) => key + 1);
  }

  function visit(next: string) {
    const nextHistory = [...history.slice(0, index + 1), next];
    setHistory(nextHistory);
    setIndex(nextHistory.length - 1);
    setRecent((items) => [next, ...items.filter((item) => item !== next)].slice(0, 5));
    show(next);
  }

  function open(event: FormEvent) {
    event.preventDefault();
    const next = parseBrowserUrl(draft);
    if (!next) {
      setError(draft.trim() ? "只支持以 http:// 或 https:// 开头的绝对地址" : "请输入 http:// 或 https:// 开头的绝对地址");
      return;
    }
    visit(next);
  }

  function goBack() {
    if (index <= 0) return;
    const nextIndex = index - 1;
    setIndex(nextIndex);
    show(history[nextIndex]!);
  }

  function goForward() {
    if (index >= history.length - 1) return;
    const nextIndex = index + 1;
    setIndex(nextIndex);
    show(history[nextIndex]!);
  }

  const canBack = url !== undefined && index > 0;
  const canForward = url !== undefined && index >= 0 && index < history.length - 1;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <form onSubmit={open} className="flex shrink-0 items-center gap-1.5 border-b border-border p-2">
        <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" size="icon-sm" variant="ghost" aria-label="后退" disabled={!canBack}
              onClick={goBack}><ArrowLeft /></Button>
          </TooltipTrigger>
          <TooltipContent>后退</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button type="button" size="icon-sm" variant="ghost" aria-label="前进" disabled={!canForward}
              onClick={goForward}><ArrowRight /></Button>
          </TooltipTrigger>
          <TooltipContent>前进</TooltipContent>
        </Tooltip>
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
        {url && (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button type="button" size="icon-sm" variant="ghost" aria-label="关闭网页"
                onClick={() => { setError(""); setUrl(undefined); }}><X /></Button>
            </TooltipTrigger>
            <TooltipContent>关闭网页</TooltipContent>
          </Tooltip>
        )}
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
              {recent.length > 0 && (
                <div role="group" aria-label="最近访问" className="flex min-w-0 max-w-full flex-wrap justify-center gap-1.5">
                  {recent.map((item) => (
                    <Button key={item} type="button" size="xs" variant="outline" title={item}
                      className="max-w-full justify-start px-2 font-mono text-[11px]"
                      onClick={() => visit(item)}>
                      <span className="min-w-0 truncate">{item}</span>
                    </Button>
                  ))}
                </div>
              )}
            </Empty>
          </div>
        )}
      </div>
    </div>
  );
}
