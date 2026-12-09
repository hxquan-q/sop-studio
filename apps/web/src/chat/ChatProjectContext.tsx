import { ChevronDown } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverHeader, PopoverTitle, PopoverTrigger } from "@/components/ui/popover";
import type { Conversation } from "../model/Conversation";
import type { Project } from "../model/Project";

export function ChatProjectContext({ cid, conversation, workspace, projectNames }: {
  cid?: string;
  conversation?: Pick<Conversation, "id" | "projectId">;
  workspace?: Pick<Project, "id" | "name">;
  projectNames: ReadonlyMap<string, string>;
}) {
  if (cid && conversation?.id !== cid) return null;
  const projectId = cid ? conversation?.projectId : workspace?.id;
  if (!projectId) return cid ? <span className="text-xs text-muted-foreground">未归项目</span> : null;
  const name = workspace?.id === projectId ? workspace.name : projectNames.get(projectId);
  if (!name) return <span className="text-xs text-muted-foreground">归属项目暂不可用</span>;
  const foreign = Boolean(cid && workspace && projectId !== workspace.id);
  const label = cid ? foreign ? "其他项目" : "归属项目" : "当前项目";

  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="xs" aria-label={`${label}：${name}`}
          className="h-6 max-w-full min-w-0 justify-start gap-1 px-0.5 text-xs font-normal text-muted-foreground">
          {foreign && <span className="shrink-0 font-medium text-warning">其他项目</span>}
          <span className="min-w-0 truncate">{name}</span>
          <ChevronDown aria-hidden="true" className="size-3 shrink-0" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" collisionPadding={8} aria-label="对话项目归属"
        className="max-h-(--radix-popover-content-available-height) max-w-[calc(100dvw-1rem)] overflow-y-auto">
        <PopoverHeader>
          <PopoverTitle className="text-xs text-muted-foreground">{label}</PopoverTitle>
          <p className="text-sm font-medium wrap-anywhere">{name}</p>
        </PopoverHeader>
      </PopoverContent>
    </Popover>
  );
}
