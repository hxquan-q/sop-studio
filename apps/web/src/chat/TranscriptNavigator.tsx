import { ArrowUpRight, FileSpreadsheet, ListTree, MessageSquare, Paperclip, ShieldQuestionMark, Wrench, X } from "lucide-react";
import { useImperativeHandle, useMemo, useRef, useState, type RefObject } from "react";
import { Button } from "@/components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandShortcut } from "@/components/ui/command";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useMessageScroller } from "@/components/ui/message-scroller";
import type { ThreadContext } from "./Thread";
import { readDirectory, type DirectoryKind, type TranscriptDestination } from "./turnNavigation";

const GROUPS = [
  { id: "decision", title: "待处理", Icon: ShieldQuestionMark },
  { id: "active", title: "正在执行", Icon: Wrench },
  { id: "artifact", title: "可查看产物", Icon: FileSpreadsheet },
  { id: "turn", title: "对话轮次", Icon: MessageSquare },
] as const satisfies {id: DirectoryKind; title: string; Icon: typeof Wrench}[];

export type TranscriptJump = (target: TranscriptDestination) => boolean;

export function TranscriptNavigator({ ctx, jumpRef }: {
  ctx: ThreadContext;
  jumpRef: RefObject<TranscriptJump | null>;
}) {
  const { scrollToMessage } = useMessageScroller();
  const [open, setOpen] = useState(false);
  const pending = useRef<TranscriptDestination | undefined>(undefined);
  const searchRef = useRef<HTMLInputElement>(null);

  function jump({ messageId, focusId }: TranscriptDestination) {
    const target = document.getElementById(focusId);
    if (!target?.isConnected || !scrollToMessage(messageId, { align: "start", behavior: "instant" })) return false;
    if (target.getAttribute("data-message-id") !== messageId) target.scrollIntoView?.({ block: "nearest", behavior: "instant" });
    target.focus({ preventScroll: true });
    return true;
  }

  useImperativeHandle(jumpRef, () => jump, [scrollToMessage]);

  if (!ctx.state.items.some((item) => item.kind === "turn")) return null;
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <Tooltip>
        <TooltipTrigger asChild>
          <DialogTrigger asChild>
            <Button type="button" size="icon-sm" variant="ghost" aria-label="对话目录"><ListTree /></Button>
          </DialogTrigger>
        </TooltipTrigger>
        <TooltipContent>在当前对话中定位</TooltipContent>
      </Tooltip>
      <DialogContent showCloseButton={false} className="top-[14%] max-h-[72dvh] translate-y-0 gap-2 p-2 sm:max-w-xl"
        onOpenAutoFocus={(event) => { if (searchRef.current) { event.preventDefault(); searchRef.current.focus(); } }}
        onCloseAutoFocus={(event) => {
          const target = pending.current;
          pending.current = undefined;
          if (target && jump(target)) event.preventDefault();
        }}>
        <DialogHeader className="flex flex-row items-start justify-between gap-2 px-2 pt-1">
          <div className="min-w-0">
            <DialogTitle className="text-sm">对话目录</DialogTitle>
            <DialogDescription className="mt-1 text-xs">在当前对话中定位请求、待处理事项和可查看的产物。</DialogDescription>
          </div>
          <DialogClose asChild>
            <Button size="icon-sm" variant="ghost" aria-label="关闭目录"><X /></Button>
          </DialogClose>
        </DialogHeader>
        {open && <DirectoryList ctx={ctx} searchRef={searchRef} onChoose={(target) => { pending.current = target; setOpen(false); }} />}
      </DialogContent>
    </Dialog>
  );
}

function DirectoryList({ ctx, searchRef, onChoose }: { ctx: ThreadContext; searchRef: RefObject<HTMLInputElement | null>; onChoose: (item: TranscriptDestination) => void }) {
  const [query, setQuery] = useState("");
  const entries = useMemo(() => readDirectory(ctx), [ctx.state, ctx.feedAvailable, ctx.stopping, ctx.cid, ctx.conversationProject, ctx.conversationLoaded, ctx.activeProjectId, ctx.ws, ctx.turns, ctx.unavailableQuestion]);
  const normalize = (value: string) => value.normalize("NFKC").toLocaleLowerCase();
  const normalized = normalize(query.trim()).split(/\s+/).filter(Boolean);
  const matches = entries.filter(({ title, detail, search }) => {
    const text = normalize(`${title} ${detail} ${search ?? ""}`);
    return normalized.every((term) => text.includes(term));
  });
  const limit = normalized.length ? 24 : 8;
  return (
    <Command label="搜索当前对话" loop shouldFilter={false}>
      <CommandInput ref={searchRef} aria-label="搜索当前对话" placeholder="搜索请求、附件或修订号" value={query} onValueChange={setQuery} />
      <CommandList className="max-h-[46dvh]">
        <CommandEmpty>没有找到匹配位置</CommandEmpty>
        {GROUPS.map(({ id, title, Icon }) => {
          const group = matches.filter((item) => item.group === id);
          return group.length ? <CommandGroup key={id} heading={`${title} · ${group.length}`}>
            {group.slice(0, limit).map((item) => {
              const files = item.attachments;
              const RowIcon = files ? Paperclip : Icon;
              const origin = files?.source === "follow-up" ? "补充消息" : "首条消息";
              const firstFile = files?.names[0];
              const matchingFile = normalized.length ? files?.names.find((name) => {
                const filename = normalize(name);
                return normalized.every((term) => filename.includes(term));
              }) : undefined;
              const shownFile = matchingFile ?? (files?.only ? undefined : firstFile);
              return (
                <CommandItem key={item.id} value={item.id} onSelect={() => onChoose(item)}
                  className="min-h-9 min-w-0 items-start">
                  <RowIcon aria-hidden="true" className="mt-0.5 shrink-0 text-muted-foreground" />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="line-clamp-2 min-w-0 text-sm wrap-anywhere" title={files?.only ? firstFile : undefined}>{item.title}</span>
                    {shownFile && shownFile !== item.title && <span className="min-w-0 truncate text-xs text-muted-foreground" title={shownFile}>{shownFile}</span>}
                    <span className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-muted-foreground">
                      <span>{item.detail}</span>
                      {files && <>
                        <span aria-hidden="true">·</span><span className="whitespace-nowrap">{origin}</span>
                        <span aria-hidden="true">·</span><span className="whitespace-nowrap tabular-nums">{files.names.length} 个附件</span>
                      </>}
                    </span>
                  </span>
                  <CommandShortcut aria-hidden="true" className="mt-0.5 shrink-0"><ArrowUpRight /></CommandShortcut>
                </CommandItem>
              );
            })}
          </CommandGroup> : null;
        })}
      </CommandList>
      {matches.length > GROUPS.reduce((total, item) => total + Math.min(limit, matches.filter((entry) => entry.group === item.id).length), 0)
        && <p className="border-t px-2 pt-2 text-xs text-muted-foreground">每组先列最近的匹配项。搜索可定位更早的内容。</p>}
    </Command>
  );
}
