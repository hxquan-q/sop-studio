import { FileBox, FileSpreadsheet, FileText, ScanSearch, X } from "lucide-react";
import { useRef } from "react";
import {
  Attachment, AttachmentAction, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia, AttachmentTitle,
} from "@/components/ui/attachment";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { formatBytes } from "../lib/labels";
import type { Attachment as UploadedAttachment } from "../model/Attachment";

export type DraftFile = {
  id: number;
  file: File;
  kind: "unchecked" | "attachment" | "finished";
  receipt?: UploadedAttachment;
  error?: { action: FileAction; message: string; replaceable?: boolean };
};

export type FileAction = "check" | "upload" | "workbook";

function WorkbookCheckActions({ entry, action, locked, check, replace }: {
  entry: DraftFile;
  action?: FileAction;
  locked: boolean;
  check: (entry: DraftFile) => void;
  replace: (id: number, file: File) => boolean;
}) {
  const checkButton = useRef<HTMLButtonElement>(null);
  const replacement = useRef<HTMLInputElement>(null);
  const { file, error } = entry;
  return (
    <>
      {error?.replaceable && (
        <>
          <Button type="button" size="xs" variant="outline" disabled={locked} aria-label={`更换 XLSX：${file.name}`}
            onClick={() => replacement.current?.click()}>更换 XLSX</Button>
          <input ref={replacement} type="file" accept=".xlsx" hidden onChange={(event) => {
            const next = event.currentTarget.files?.[0];
            event.currentTarget.value = "";
            if (next && replace(entry.id, next)) checkButton.current?.focus({ preventScroll: true });
          }} />
        </>
      )}
      <Button ref={checkButton} size="xs" variant="outline" aria-disabled={locked} aria-busy={action === "check" || undefined}
        className="aria-disabled:opacity-50" aria-label={`${error ? "重新检查" : "检查"} XLSX：${file.name}`} onClick={() => { if (!locked) check(entry); }}>
        <ScanSearch data-icon="inline-start" />{error ? "重新检查" : "检查 XLSX"}
      </Button>
    </>
  );
}

export function DraftAttachments({ files, active, locked, workbookLocked, localLocked, canReturn, check, replace, useAsAttachment, workbook, remove }: {
  files: readonly DraftFile[];
  active?: { id: number; action: FileAction };
  locked: boolean;
  workbookLocked: boolean;
  localLocked: boolean;
  canReturn: boolean;
  check: (entry: DraftFile) => void;
  replace: (id: number, file: File) => boolean;
  useAsAttachment: (entry: DraftFile) => void;
  workbook: (entry: DraftFile, action: "layout" | "return") => void;
  remove: (id: number) => void;
}) {
  if (!files.length) return null;
  return (
    <div className="flex w-full min-w-0 flex-col gap-1">
      <div className="flex gap-1.5 text-xs font-medium text-muted-foreground">
        <span>待发文件</span><span className="tabular-nums">{files.length}</span>
      </div>
      <AttachmentGroup aria-label="待发文件" role="list"
        className="grid w-full grid-cols-1 gap-1.5 overflow-x-hidden max-h-52 overflow-y-auto px-0.5 @min-[32rem]/agent:grid-cols-2">
        {files.map((entry) => {
          const { file, id, kind, receipt, error } = entry;
          const action = active?.id === id ? active.action : undefined;
          const Icon = /\.xlsx$/i.test(file.name) ? FileSpreadsheet : /\.(stp|step)$/i.test(file.name) ? FileBox : FileText;
          const description = action === "upload" ? "正在上传" : action === "check" ? "正在检查 XLSX"
            : action === "workbook" ? "正在处理工作簿"
            : error?.action === "upload" ? "上传未确认"
            : error?.action === "check" ? "XLSX 检查未完成"
            : kind === "finished" ? "成品 SOP · 待选择用途"
            : kind === "unchecked" ? "待检查 XLSX" : receipt ? "已上传 · 待发送" : "本地附件";
          return <div role="listitem" key={id} className="min-w-0">
            <Attachment className="w-full min-w-0 items-stretch gap-1 p-1" size="xs"
              state={active?.id === id ? action === "upload" ? "uploading" : "processing" : error ? "error" : receipt ? "done" : "idle"}>
              <AttachmentMedia>{action ? <Spinner aria-hidden="true" /> : <Icon aria-hidden="true" />}</AttachmentMedia>
              <AttachmentContent>
                <AttachmentTitle className="line-clamp-2 whitespace-normal wrap-anywhere" title={file.name}>{file.name}</AttachmentTitle>
                <AttachmentDescription>{description} · {formatBytes(file.size)}</AttachmentDescription>
              </AttachmentContent>
              <AttachmentActions className="self-center">
                <AttachmentAction aria-label={`移除 ${file.name}`} disabled={localLocked} onClick={() => remove(id)}><X /></AttachmentAction>
              </AttachmentActions>
              {kind !== "attachment" && (
                <div className="flex w-full min-w-0 flex-wrap gap-1 px-1 pb-1">
                  {kind === "unchecked" ? (
                    <WorkbookCheckActions entry={entry} action={action} locked={workbookLocked} check={check} replace={replace} />
                  ) : <>
                    <Button size="xs" variant="outline" disabled={workbookLocked} onClick={() => workbook(entry, "layout")}>抽取版式</Button>
                    {canReturn && <Button size="xs" variant="outline" disabled={locked} onClick={() => workbook(entry, "return")}>回传复审</Button>}
                    <Button size="xs" variant="outline" disabled={locked} onClick={() => useAsAttachment(entry)}>作为附件</Button>
                  </>}
                </div>
              )}
              {error && <p role="alert" className="basis-full px-1 pb-0.5 text-xs text-destructive wrap-anywhere">{error.message}</p>}
            </Attachment>
          </div>;
        })}
      </AttachmentGroup>
    </div>
  );
}
