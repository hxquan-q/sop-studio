import { Keyboard } from "lucide-react";
import { useEffect } from "react";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Kbd } from "@/components/ui/kbd";

const OPEN_SHORTCUTS = "sop-studio:open-shortcuts";

export function requestShortcuts() {
  window.dispatchEvent(new Event(OPEN_SHORTCUTS));
}

type ShortcutRow = { label: string; keys: string[][]; alternatives?: string[][] };

const GROUPS: { title: string; rows: ShortcutRow[] }[] = [
  {
    title: "工作台导航",
    rows: [
      { label: "切换侧栏", keys: [["Ctrl", "B"]] },
      { label: "切换右侧面板", keys: [["Ctrl", "\\"]] },
      { label: "查找工序或修订", keys: [["Ctrl", "K"]] },
      { label: "快捷键速查", keys: [["?"]] },
    ],
  },
  {
    title: "对话操作",
    rows: [
      { label: "新对话", keys: [["Ctrl", "N"]] },
      { label: "切换对话模式", keys: [["Shift", "Tab"]] },
      { label: "发送消息", keys: [["Enter"]], alternatives: [["Ctrl", "Enter"]] },
      { label: "快捷指令", keys: [["/"]] },
      { label: "@ 引用", keys: [["@"]] },
      { label: "停止", keys: [["Esc"]] },
    ],
  },
  {
    title: "画布与设置",
    rows: [
      { label: "模型与设置", keys: [["Ctrl", ","]] },
      { label: "关闭弹窗或面板", keys: [["Esc"]] },
    ],
  },
];

export function ShortcutsDialog({ open, onOpenChange }: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.repeat || event.ctrlKey || event.metaKey || event.altKey) return;
      if (event.key !== "?") return;
      const target = event.target instanceof HTMLElement ? event.target : null;
      if (target && (target.closest("input, textarea, select, [contenteditable='true']") || target.isContentEditable)) return;
      if (document.querySelector('[role="dialog"][data-state="open"]')) return;
      event.preventDefault();
      onOpenChange(true);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [onOpenChange]);

  useEffect(() => {
    const request = () => onOpenChange(true);
    window.addEventListener(OPEN_SHORTCUTS, request);
    return () => window.removeEventListener(OPEN_SHORTCUTS, request);
  }, [onOpenChange]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent aria-describedby={undefined} className="gap-3 p-4 sm:max-w-lg">
        <DialogHeader className="flex-row items-center gap-2">
          <Keyboard aria-hidden="true" className="size-4 text-muted-foreground" />
          <DialogTitle className="text-sm">快捷键</DialogTitle>
        </DialogHeader>
        <div className="grid gap-3">
          {GROUPS.map((group) => (
            <section key={group.title} aria-label={group.title} className="min-w-0">
              <h3 className="mb-1 px-0.5 text-[11px] font-medium text-muted-foreground">{group.title}</h3>
              <dl className="grid grid-cols-1 gap-x-6 rounded-lg border border-border/70 bg-card/60 px-3 py-1 sm:grid-cols-2">
                {group.rows.map((row) => (
                  <div key={row.label}
                    className="flex h-8 items-center justify-between gap-3 border-b border-border/50 text-[13px] last:border-b-0 sm:[&:nth-last-child(-n+2)]:border-b-0">
                    <dt className="truncate text-muted-foreground">{row.label}</dt>
                    <dd className="flex shrink-0 items-center gap-1">
                      {row.keys.map((combo, index) => (
                        <span key={index} className="inline-flex items-center gap-1">
                          {combo.map((key) => <Kbd key={key}>{key}</Kbd>)}
                        </span>
                      ))}
                      {row.alternatives && (
                        <>
                          <span className="text-[11px] text-muted-foreground">/</span>
                          {row.alternatives.map((combo, index) => (
                            <span key={index} className="inline-flex items-center gap-1">
                              {combo.map((key) => <Kbd key={key}>{key}</Kbd>)}
                            </span>
                          ))}
                        </>
                      )}
                    </dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
        </div>
      </DialogContent>
    </Dialog>
  );
}
