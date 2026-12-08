import { FileSpreadsheet, ListOrdered, Search } from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList, CommandShortcut } from "@/components/ui/command";
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Kbd } from "@/components/ui/kbd";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { originLabel, stateLabels } from "../lib/labels";
import type { Project } from "../model/Project";
import type { Revision } from "../model/Revision";

export function ProjectSearch({ project, revisions = [], onOperation, onRevision }: {
  project?: Project;
  revisions?: readonly Revision[];
  onOperation: (id: string) => void;
  onRevision: (number: number) => void;
}) {
  const [open, setOpen] = useState(false);
  const route = project?.route ?? [];
  const available = route.length > 0 || revisions.length > 0;
  useEffect(() => {
    if (!available) return;
    const key = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.repeat || event.shiftKey || event.altKey ||
        !(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "k" || document.querySelector('[role="dialog"][data-state="open"]')) return;
      event.preventDefault();
      setOpen(true);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [available]);

  if (!available) return null;
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <Tooltip>
        <TooltipTrigger asChild>
          <DialogTrigger asChild>
            <Button variant="ghost" size="icon-sm" aria-label="查找工序或修订"><Search /></Button>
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
          </CommandList>
        </Command>
      </DialogContent>
    </Dialog>
  );
}
