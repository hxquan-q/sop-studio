import { Check, CircleAlert, File, ScanSearch, Upload, X } from "lucide-react";
import { useEffect, useRef } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia } from "@/components/ui/item";
import { Separator } from "@/components/ui/separator";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { WorkbenchSection, WorkbenchStatus } from "@/components/workbench";
import { repeatedFiles, type SourceIntake } from "../shell/useSourceIntake";

function fileSize(size: number) {
  if (size < 1024) return `${size} B`;
  if (size < 1024 ** 2) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / 1024 ** 2).toFixed(1)} MB`;
}

export function SourceUploadQueue({ intake, locked, focusPicker, reviewFiles }: {
  intake: SourceIntake; locked: boolean; focusPicker: () => void; reviewFiles: () => void;
}) {
  const { files, error, pending, placed, remove, submit } = intake;
  const repeated = repeatedFiles(files);
  const focusOnComplete = useRef(false);
  const removeRefs = useRef(new Map<number, HTMLButtonElement>());
  const focusAfterRemove = useRef<number | "picker" | undefined>(undefined);

  useEffect(() => {
    const target = focusAfterRemove.current;
    if (target === undefined) return;
    focusAfterRemove.current = undefined;
    if (target === "picker") focusPicker();
    else removeRefs.current.get(target)?.focus();
  }, [files, focusPicker]);

  useEffect(() => {
    if (!placed || !focusOnComplete.current) return;
    focusOnComplete.current = false;
    if (document.activeElement === document.body) focusPicker();
  }, [placed, focusPicker]);

  if (!files.length && !placed) return null;
  return (
    <>
      <Separator />
      {files.length ? (
        <WorkbenchSection title="待上传原件" headingLevel={3} variant="plain" className="px-4 py-3"
          meta={<span>{files.length} 个文件</span>}
          actions={<Button size="sm" className="aria-disabled:opacity-50" aria-disabled={locked || Boolean(repeated.size)}
            onClick={(event) => {
              if (locked || repeated.size) return;
              focusOnComplete.current = document.activeElement === event.currentTarget;
              void submit();
            }}>
            {pending ? <Spinner data-icon="inline-start" /> : <Upload data-icon="inline-start" />}
            {pending ? "正在上传…" : error ? "重试上传" : "上传这批原件"}
          </Button>}>
          <div className="flex flex-col gap-2">
            {error && <>
              <Alert variant="destructive">
                <CircleAlert aria-hidden="true" />
                <AlertTitle>上传结果未确认 · 待上传文件已保留</AlertTitle>
                <AlertDescription className="min-w-0 wrap-anywhere">{error}</AlertDescription>
              </Alert>
              <div><Button type="button" size="sm" variant="outline" disabled={pending} onClick={reviewFiles}>
                <ScanSearch data-icon="inline-start" />核对项目文件
              </Button></div>
            </>}
            {repeated.size > 0 && <p role="status" className="text-sm text-warning">批次内有同名文件，移除重复项后可上传</p>}
            <ItemGroup aria-label="待上传文件" className="max-h-60 min-w-0 overflow-auto rounded-md border has-data-[size=xs]:gap-0">
              {files.map(({ id, file }, index) => (
                <Item role="listitem" key={id} size="xs" className="min-w-0 flex-nowrap rounded-none border-b last:border-b-0">
                  <ItemMedia variant="icon"><File aria-hidden="true" className="text-muted-foreground" /></ItemMedia>
                  <ItemContent className="min-w-0">
                    <code className="text-xs wrap-anywhere">{file.name}</code>
                    <ItemDescription>{fileSize(file.size)}</ItemDescription>
                  </ItemContent>
                  {repeated.has(file.name.toLowerCase()) && <WorkbenchStatus tone="warning">同名</WorkbenchStatus>}
                  <ItemActions>
                    <Tooltip>
                      <TooltipTrigger asChild>
                        <Button ref={(node) => { if (node) removeRefs.current.set(id, node); else removeRefs.current.delete(id); }}
                          size="icon-sm" variant="ghost" disabled={pending} aria-label={`移除待上传文件 ${index + 1}：${file.name}`}
                          onClick={() => {
                            focusAfterRemove.current = files[index + 1]?.id ?? files[index - 1]?.id ?? "picker";
                            remove(id);
                          }}><X /></Button>
                      </TooltipTrigger>
                      <TooltipContent>移出批次</TooltipContent>
                    </Tooltip>
                  </ItemActions>
                </Item>
              ))}
            </ItemGroup>
          </div>
        </WorkbenchSection>
      ) : (
        <p role="status" className="flex items-center gap-2 px-4 py-2 text-sm text-muted-foreground">
          <Check aria-hidden="true" className="size-4" />已放入项目文件夹 {placed} 个原件
        </p>
      )}
    </>
  );
}
