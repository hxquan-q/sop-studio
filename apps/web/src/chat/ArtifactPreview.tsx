import { ArrowUpRight, Eye, RotateCcw, X } from "lucide-react";
import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger,
} from "@/components/ui/dialog";
import { Spinner } from "@/components/ui/spinner";
import { WorkbenchState } from "@/components/workbench";

export function ArtifactPreview({ title, location, fileUrl, draft, navigate }: {
  title: string; location: string; fileUrl: string; draft: boolean; navigate: () => void;
}) {
  const [state, setState] = useState<"loading" | "ready" | "failed">("loading");
  const [attempt, setAttempt] = useState(0);
  const close = useRef<HTMLButtonElement>(null);
  const navigating = useRef(false);
  const uri = attempt ? `${fileUrl}?preview-attempt=${attempt}` : fileUrl;
  return (
    <Dialog onOpenChange={(open) => {
      if (!open) return;
      navigating.current = false;
      setState("loading");
      setAttempt(0);
    }}>
      <DialogTrigger asChild>
        <Button type="button" size="xs" variant="outline" aria-label={`预览 ${title}：${location}`}>
          <Eye data-icon="inline-start" />预览
        </Button>
      </DialogTrigger>
      <DialogContent showCloseButton={false} className="max-h-[calc(100svh-2rem)] overflow-y-auto sm:max-w-3xl"
        onCloseAutoFocus={(event) => { if (navigating.current) event.preventDefault(); }}>
        <DialogHeader className="min-w-0 gap-1 pr-8">
          <DialogTitle className="wrap-anywhere">{title}</DialogTitle>
          <DialogDescription className="wrap-anywhere">{location} · {draft ? "草稿图位 PNG" : "图位 PNG"}</DialogDescription>
        </DialogHeader>
        <DialogClose asChild>
          <Button type="button" ref={close} size="icon-sm" variant="ghost" className="absolute top-2 right-2" aria-label="关闭配图预览"><X /></Button>
        </DialogClose>
        <div className="grid min-h-36 min-w-0 place-items-center overflow-hidden rounded-md border bg-muted/35">
          {state === "loading" && <p role="status" className="flex items-center gap-2 p-4 text-xs text-muted-foreground">
            <Spinner aria-hidden="true" />正在读取配图
          </p>}
          {state === "failed" && <WorkbenchState kind="error" title="无法读取配图"
            actions={<Button type="button" size="sm" variant="outline" onClick={() => {
              close.current?.focus();
              setState("loading");
              setAttempt((value) => value + 1);
            }}><RotateCcw data-icon="inline-start" />重新读取预览</Button>} />}
          {state !== "failed" && <img key={uri} src={uri} alt={`${title}，${location}`} hidden={state !== "ready"}
            className="max-h-[min(58svh,34rem)] max-w-full object-contain"
            onLoad={() => setState("ready")} onError={() => setState("failed")} />}
        </div>
        <DialogFooter>
          <DialogClose asChild><Button type="button" size="sm" variant="outline">关闭</Button></DialogClose>
          <DialogClose asChild>
            <Button type="button" size="sm" onClick={() => { navigating.current = true; navigate(); }}>
              在工序定位图位<ArrowUpRight data-icon="inline-end" />
            </Button>
          </DialogClose>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
