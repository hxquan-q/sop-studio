import { FileSpreadsheet, FolderKanban, FolderOpen, ListOrdered, MessageSquare, Search, SquarePen } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandShortcut } from "@/components/ui/command";
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Kbd } from "@/components/ui/kbd";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import type { ConversationOverview } from "../lib/chat";
import { originLabel, stateLabels } from "../lib/labels";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";

export function ProjectSearch({
  project, projects = [], revisions = [], overviews = [], currentConversationId,
  onOperation, onRevision, onSelectProject, onOpenConversation, onNewConversation, onOpenFolder,
}: {
  project?: Project;
  projects?: readonly Project[];
  revisions?: readonly Revision[];
  overviews?: readonly ConversationOverview[];
  currentConversationId?: string;
  onOperation: (id: string) => void;
  onRevision: (number: number) => void;
  onSelectProject?: (id: string) => void;
  onOpenConversation?: (overview: ConversationOverview) => void;
  onNewConversation?: () => void;
  onOpenFolder?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const route = project?.route ?? [];
  const names = useMemo(() => new Map(projects.map((item) => [item.id, item.name])), [projects]);
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.repeat || event.shiftKey || event.altKey ||
        !(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "k" || document.querySelector('[role="dialog"][data-state="open"]')) return;
      event.preventDefault();
      setOpen(true);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, []);

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <Tooltip>
        <TooltipTrigger asChild>
          <DialogTrigger asChild>
            <Button variant="ghost" size="sm" aria-label="查找工序或修订"
              className="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground">
              <Search aria-hidden="true" className="size-3.5" />
              <span className="hidden md:inline">查找…</span>
              <Kbd className="hidden md:inline-flex">Ctrl K</Kbd>
            </Button>
          </DialogTrigger>
        </TooltipTrigger>
        <TooltipContent>查找工序或修订 <Kbd>Ctrl K</Kbd></TooltipContent>
      </Tooltip>
      <DialogContent aria-describedby={undefined} showCloseButton={false} className="top-[20%] translate-y-0 gap-0 p-1 sm:max-w-lg">
        <DialogHeader className="sr-only"><DialogTitle>查找工序或修订</DialogTitle></DialogHeader>
        <Command loop label="查找工序或修订">
          <CommandInput placeholder="工序号、名称或修订" />
          <CommandList className="max-h-[50dvh]">
            <CommandEmpty>没有匹配项</CommandEmpty>
            {route.length > 0 && <CommandGroup heading="工序">
              {route.map((operation) => (
                <CommandItem key={operation.id} value={`op:${operation.id}`}
                  keywords={[operation.code, operation.name, stateLabels[operation.state.kind]]}
                  onSelect={() => { setOpen(false); onOperation(operation.id); }}>
                  <ListOrdered aria-hidden="true" className="text-muted-foreground" />
                  <code className="font-mono text-xs">{operation.code}</code>
                  <span className="min-w-0 flex-1 truncate">{operation.name}</span>
                  <CommandShortcut>{stateLabels[operation.state.kind]}</CommandShortcut>
                </CommandItem>
              ))}
            </CommandGroup>}
            {revisions.length > 0 && <CommandGroup heading="修订">
              {[...revisions].sort((a, b) => b.number - a.number).map((revision) => (
                <CommandItem key={revision.number} value={`R${revision.number}`}
                  keywords={["修订", String(revision.number), originLabel(revision.origin)]}
                  onSelect={() => { setOpen(false); onRevision(revision.number); }}>
                  <FileSpreadsheet aria-hidden="true" className="text-muted-foreground" />
                  <code className="font-mono text-xs">R{revision.number}</code>
                  <span>{originLabel(revision.origin)}</span>
                </CommandItem>
              ))}
            </CommandGroup>}
            {overviews.length > 0 && <CommandGroup heading="切换对话">
              {overviews.map((item) => {
                const conversation = item.conversation;
                const projectName = conversation.projectId ? names.get(conversation.projectId) : undefined;
                const current = conversation.id === currentConversationId;
                return (
                  <CommandItem key={conversation.id} value={`conversation:${conversation.id}`}
                    keywords={[conversation.title, projectName ?? "", current ? "当前" : ""]}
                    onSelect={() => { setOpen(false); onOpenConversation?.(item); }}>
                    <MessageSquare aria-hidden="true" className="text-muted-foreground" />
                    <span className="min-w-0 flex-1 truncate">{conversation.title}</span>
                    {projectName && <CommandShortcut>{projectName}</CommandShortcut>}
                    {item.running && <span className="shrink-0 text-[11px] text-info">执行中</span>}
                    {item.pendingQuestions > 0 && <span className="shrink-0 text-[11px] text-warning">{`待回答 ${item.pendingQuestions}`}</span>}
                  </CommandItem>
                );
              })}
            </CommandGroup>}
            {projects.length > 1 && <CommandGroup heading="切换项目">
              {projects.map((item) => (
                <CommandItem key={item.id} value={`project:${item.id}`} keywords={[item.name]}
                  onSelect={() => { setOpen(false); onSelectProject?.(item.id); }}>
                  <FolderKanban aria-hidden="true" className="text-muted-foreground" />
                  <span className="min-w-0 flex-1 truncate">{item.name}</span>
                  {item.id === project?.id && <CommandShortcut>当前</CommandShortcut>}
                </CommandItem>
              ))}
            </CommandGroup>}
            {(onNewConversation || onOpenFolder) && <CommandGroup heading="操作">
              {onNewConversation && (
                <CommandItem value="action:new-conversation" keywords={["新对话", "新建"]}
                  onSelect={() => { setOpen(false); onNewConversation(); }}>
                  <SquarePen aria-hidden="true" className="text-muted-foreground" />
                  <span>新对话</span>
                </CommandItem>
              )}
              {onOpenFolder && (
                <CommandItem value="action:open-folder" keywords={["打开项目文件夹", "文件夹"]}
                  onSelect={() => { setOpen(false); onOpenFolder(); }}>
                  <FolderOpen aria-hidden="true" className="text-muted-foreground" />
                  <span>打开项目文件夹</span>
                </CommandItem>
              )}
            </CommandGroup>}
          </CommandList>
        </Command>
      </DialogContent>
    </Dialog>
  );
}
