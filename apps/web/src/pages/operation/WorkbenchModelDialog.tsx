import { lazy, Suspense, useRef, useState } from "react";
import { Box } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Spinner } from "@/components/ui/spinner";

export const LazyModelViewer = lazy(() =>
  import("./ModelViewer").then(({ ModelViewer }) => ({ default: ModelViewer })),
);

export function ModelViewerFallback() {
  return (
    <div role="status" className="flex items-center gap-2 rounded-lg border bg-card px-4 py-6 text-sm text-muted-foreground">
      <Spinner aria-hidden="true" />载入三维模型模块…
    </div>
  );
}

export function WorkbenchModelDialog({ projectId, disabled }: { projectId: string; disabled: boolean }) {
  const [open, setOpen] = useState(false);
  const title = useRef<HTMLHeadingElement>(null);
  return <Dialog open={open} onOpenChange={setOpen}>
    <DialogTrigger asChild>
      <Button type="button" variant="ghost" size="sm" disabled={disabled}>
        <Box data-icon="inline-start" />三维模型
      </Button>
    </DialogTrigger>
    {open && <DialogContent showCloseButton={false}
      className="grid min-w-0 max-h-[calc(100dvh-1.5rem)] grid-rows-[auto_minmax(0,1fr)_auto] gap-0 overflow-hidden p-0 sm:max-w-3xl"
      onOpenAutoFocus={(event) => { event.preventDefault(); title.current?.focus(); }}>
      <header className="border-b px-4 py-3">
        <DialogTitle tabIndex={-1} ref={title} className="outline-none">工序三维模型</DialogTitle>
        <DialogDescription className="sr-only">查看当前项目的模型，不生成工序图。</DialogDescription>
      </header>
      <div className="min-h-0 overflow-y-auto overscroll-contain px-4 py-3">
        <Suspense fallback={<ModelViewerFallback />}>
          <LazyModelViewer projectId={projectId} mode="browse" />
        </Suspense>
      </div>
      <footer className="flex justify-end border-t bg-muted/30 px-4 py-2">
        <DialogClose asChild><Button type="button" variant="outline" size="sm" className="min-h-11 sm:min-h-8">返回纸面</Button></DialogClose>
      </footer>
    </DialogContent>}
  </Dialog>;
}
