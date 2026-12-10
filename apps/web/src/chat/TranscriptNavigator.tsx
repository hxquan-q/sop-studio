import { ArrowUpRight, FileSpreadsheet, ListTree, MessageSquare, Paperclip, ShieldQuestionMark, Wrench, X } from "lucide-react";
import { useImperativeHandle, useMemo, useRef, useState, type RefObject } from "react";
import { Button } from "@/components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandShortcut } from "@/components/ui/command";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useMessageScroller } from "@/components/ui/message-scroller";
import type { ThreadContext } from "./Thread";
import { questionDestination, readDirectory, type DirectoryEntry, type DirectoryKind, type TranscriptDestination } from "./turnNavigation";

const GROUPS = [
  { id: "decision", title: "待处理", Icon: ShieldQuestionMark },
  { id: "active", title: "正在执行", Icon: Wrench },
  { id: "artifact", title: "可查看产物", Icon: FileSpreadsheet },
  { id: "turn", title: "对话轮次", Icon: MessageSquare },
] as const satisfies {id: DirectoryKind; title: string; Icon: typeof Wrench}[];

export type TranscriptJump = (target: TranscriptDestination) => boolean;
export type QuestionsOpener = (origin: HTMLButtonElement) => void;

export function TranscriptNavigator({ ctx, jumpRef, openQuestionsRef }: {
  ctx: ThreadContext;
  jumpRef: RefObject<TranscriptJump | null>;
  openQuestionsRef: RefObject<QuestionsOpener | null>;
}) {
  const { scrollToMessage } = useMessageScroller();
  const [open, setOpen] = useState(false);
  const [questionsOnly, setQuestionsOnly] = useState(false);
  const pending = useRef<{ entry: DirectoryEntry; cid: string | undefined } | undefined>(undefined);
  const returnTo = useRef<HTMLButtonElement | null>(null);
  const latest = useRef(ctx);
  latest.current = ctx;
  const searchRef = useRef<HTMLInputElement>(null);

  function jump({ messageId, focusId }: TranscriptDestination) {
    const target = document.getElementById(focusId);
    if (!target?.isConnected || !scrollToMessage(messageId, { align: "start", behavior: "instant" })) return false;
    const trace = target.closest("details");
    if (trace) trace.open = true;
    if (target.getAttribute("data-message-id") !== messageId) target.scrollIntoView?.({ block: "nearest", behavior: "instant" });
    target.focus({ preventScroll: true });
    return document.activeElement === target;
  }

  useImperativeHandle(jumpRef, () => jump, [scrollToMessage]);
  useImperativeHandle(openQuestionsRef, () => (origin) => {
    returnTo.current = origin;
    setQuestionsOnly(true);
    setOpen(true);
  }, []);

  function stillAvailable(entry: DirectoryEntry) {
    if (entry.questionId === undefined) return true;
    const current = latest.current;
    if (!current.feedAvailable || current.stopping || current.conversationLoaded === false) return false;
    const next = questionDestination(current.state, entry.questionId, current.turns, current.unavailableQuestion);
    return next?.focusId === entry.focusId && next.messageId === entry.messageId;
  }

  if (!ctx.state.items.some((item) => item.kind === "turn")) return null;
  return (
    <Dialog open={open} onOpenChange={(shown) => {
      if (shown) {
        returnTo.current = null;
        setQuestionsOnly(false);
      }
      setOpen(shown);
    }}>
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
          const origin = returnTo.current;
          returnTo.current = null;
          if (target && target.cid === latest.current.cid && stillAvailable(target.entry) && jump(target.entry)) {
            event.preventDefault();
          } else if (origin?.isConnected) {
            event.preventDefault();
            origin.focus({ preventScroll: true });
          }
        }}>
        <DialogHeader className="flex flex-row items-start justify-between gap-2 px-2 pt-1">
          <div className="min-w-0">
            <DialogTitle className="text-sm">{questionsOnly ? "待答提问" : "对话目录"}</DialogTitle>
            <DialogDescription className={questionsOnly ? "sr-only" : "mt-1 text-xs"}>{questionsOnly
              ? "在当前对话中定位仍可回答的提问。" : "在当前对话中定位请求、待处理事项和可查看的产物。"}</DialogDescription>
          </div>
          <DialogClose asChild>
            <Button size="icon-sm" variant="ghost" aria-label={questionsOnly ? "关闭待答提问" : "关闭目录"}><X /></Button>
          </DialogClose>
        </DialogHeader>
        {open && <DirectoryList ctx={ctx} questionsOnly={questionsOnly} searchRef={searchRef} onChoose={(entry) => { pending.current = { entry, cid: ctx.cid }; setOpen(false); }} />}
      </DialogContent>
    </Dialog>
  );
}

function DirectoryList({ ctx, questionsOnly, searchRef, onChoose }: {
  ctx: ThreadContext; questionsOnly: boolean; searchRef: RefObject<HTMLInputElement | null>; onChoose: (item: DirectoryEntry) => void;
}) {
  const [query, setQuery] = useState("");
  const entries = useMemo(() => readDirectory(ctx), [ctx.state, ctx.feedAvailable, ctx.stopping, ctx.cid, ctx.conversationProject, ctx.conversationLoaded, ctx.activeProjectId, ctx.ws, ctx.turns, ctx.unavailableQuestion]);
  const normalize = (value: string) => value.normalize("NFKC").toLocaleLowerCase();
  const normalized = normalize(query.trim()).split(/\s+/).filter(Boolean);
  const matches = entries.filter(({ questionId, title, detail, search }) => {
    if (questionsOnly && questionId === undefined) return false;
    const text = normalize(`${title} ${detail} ${search ?? ""}`);
    return normalized.every((term) => text.includes(term));
  });
  const limit = normalized.length ? 24 : 8;
  return (
    <Command label={questionsOnly ? "搜索待答提问" : "搜索当前对话"} loop shouldFilter={false}>
      <CommandInput ref={searchRef} aria-label={questionsOnly ? "搜索待答提问" : "搜索当前对话"}
        placeholder={questionsOnly ? "搜索待答提问" : "搜索请求、附件或修订号"} value={query} onValueChange={setQuery} />
      <CommandList className="max-h-[46dvh]">
        <CommandEmpty>{questionsOnly && (!ctx.feedAvailable || ctx.conversationLoaded === false)
          ? "待答状态未同步" : questionsOnly && !entries.some((entry) => entry.questionId !== undefined)
            ? "没有仍可回答的提问" : "没有找到匹配位置"}</CommandEmpty>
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
