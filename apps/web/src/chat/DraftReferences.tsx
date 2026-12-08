import { AtSign, FileText, X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { MentionItem } from "./labels";

function ReferenceBadge({ label, detail, focus, remove }: {
  label: string; detail?: string; focus?: boolean; remove: () => void;
}) {
  const Icon = focus ? FileText : AtSign;
  const name = detail ? `${label} · ${detail}` : label;
  return (
    <Badge asChild variant="outline" className="h-auto min-h-6 max-w-full gap-1 pr-0.5 font-normal text-muted-foreground">
      <li>
        <Icon aria-hidden="true" />
        <span className="min-w-0 truncate" title={name}>{name}</span>
        <Button type="button" size="icon-xs" variant="ghost" className="size-5 shrink-0 rounded-full"
          aria-label={focus ? "去掉焦点" : `移除引用：${name}`} onClick={remove}><X /></Button>
      </li>
    </Badge>
  );
}

export function DraftReferences({ focus, references, removeFocus, remove }: {
  focus?: string; references: readonly MentionItem[]; removeFocus: () => void; remove: (value: string) => void;
}) {
  if (!focus && !references.length) return null;
  return (
    <div className="flex w-full min-w-0 flex-col gap-1">
      <span className="text-xs font-medium text-muted-foreground">项目引用</span>
      <ul aria-label="项目引用" className="flex max-h-24 w-full min-w-0 flex-wrap items-start gap-1 overflow-y-auto px-0.5 py-0.5">
        {focus && <ReferenceBadge focus label={`当前：${focus}`} remove={removeFocus} />}
        {references.map((item) => (
          <ReferenceBadge key={item.value} label={`${item.group} · ${item.label}`} detail={item.detail}
            remove={() => remove(item.value)} />
        ))}
      </ul>
    </div>
  );
}
