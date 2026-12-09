import {
  ArrowUp, Check, ChevronDown, Eye, FileSpreadsheet, FileText, FileUp, Hammer, ListTodo, MessageCircle, Paperclip, Square, TriangleAlert, X,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useId, useRef, useState, useSyncExternalStore, type DragEvent, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import {
  Attachment, AttachmentAction, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia,
  AttachmentTitle,
} from "@/components/ui/attachment";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupTextarea } from "@/components/ui/input-group";
import { Mention, MentionContent, MentionInput, MentionItem } from "@/components/ui/mention";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { createLayoutDraft, errorText, recognizeWorkbook, uploadRevision } from "../lib/api";
import { announceWrites, uploadAttachment } from "../lib/chat";
import { formatBytes } from "../lib/labels";
import { navigate } from "../lib/route";
import { attachmentDraft, bindAttachmentDraft, type UploadItem } from "./attachmentDraft";
import { readDraft, saveDraft } from "./drafts";
import type { ChatMode } from "../model/ChatMode";
import type { ChatSettings } from "../model/ChatSettings";
import type { ModelRef } from "../model/ModelRef";
import type { Reference } from "../model/Reference";
import type { UserMessage } from "../model/UserMessage";
import { focusLabel, mentionItems, mentionReferences, modeLabels, type Workspace } from "./labels";
import { usableModels } from "./useChatSettings";

const MODES: { mode: ChatMode; icon: LucideIcon }[] = [
  { mode: "dispatch", icon: Hammer },
  { mode: "plan", icon: ListTodo },
  { mode: "ask", icon: MessageCircle },
];

const PLACEHOLDERS: Record<ChatMode, string> = {
  dispatch: "派活，@ 引用工序、零件或页面",
  plan: "说要做什么，先出计划给你确认",
  ask: "问点什么，@ 引用工序、零件或页面",
};

const WORKBOOK = /\.xlsx$/i;

export function Composer({
  draftKey, ws, projectId, focus, settings, mode, model, onMode, onModel, running, stopping = false, disabled, value, onValue, inputRef,
  pickRef, ledger, alert, ensureConversation, onSend, onStop, run,
}: {
  /** 这段输入所属的对话；还没建出来时为空。没发出的引用和附件按它记着。 */
  draftKey?: string;
  ws?: Workspace;
  /** 成品 SOP 可以回传复审到的项目：这段对话所属、且正打开着的项目。 */
  projectId?: string;
  /** 编审页当前打开的对象，发出时随消息交给 Agent，可以去掉。 */
  focus?: Reference;
  settings?: ChatSettings;
  mode: ChatMode;
  model?: ModelRef;
  onMode: (mode: ChatMode) => void;
  onModel: (model: ModelRef) => void;
  running: boolean;
  /** 已发出停止，这一轮还没结束：不能再停，也不能发送。 */
  stopping?: boolean;
  /** 没有可用的模型服务。 */
  disabled: boolean;
  value: string;
  onValue: (text: string) => void;
  inputRef: RefObject<HTMLTextAreaElement | null>;
  /** 挂上打开文件选择框的函数。 */
  pickRef?: RefObject<(() => void) | null>;
  ledger?: ReactNode;
  alert?: ReactNode;
  ensureConversation: () => Promise<string>;
  /** 交一条消息，成功后清空输入框。 */
  onSend: (message: UserMessage, interrupt: boolean) => Promise<boolean>;
  onStop: () => void;
  run: (action: () => Promise<unknown>) => Promise<boolean>;
}) {
  const attachmentStatusId = useId();
  const [mentions, setMentions] = useState<string[]>(() => readDraft(draftKey).mentions);
  const [mentionOpen, setMentionOpen] = useState(false);
  const [files] = useState(() => attachmentDraft(draftKey));
  const { items: uploads } = useSyncExternalStore(files.subscribe, files.getSnapshot);
  const attachments = files.receipts();
  const sendInFlight = useRef(false);
  const [sending, setSending] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [dismissed, setDismissed] = useState("");
  const [workbooks, setWorkbooks] = useState<File[]>([]);
  const [recognizing, setRecognizing] = useState(0);
  const recognizingRef = useRef(0);
  const [acting, setActing] = useState(false);
  const dragDepth = useRef(0);
  const fileInput = useRef<HTMLInputElement>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => saveDraft(draftKey, { mentions }), [draftKey, mentions]);

  useEffect(() => {
    if (!pickRef) return;
    pickRef.current = () => fileInput.current?.click();
    return () => {
      pickRef.current = null;
    };
  }, [pickRef]);

  const focusKey = focus ? JSON.stringify(focus) : "";
  const focusOn = focus && dismissed !== focusKey ? focus : undefined;
  const providers = usableModels(settings);
  const spec = providers.find((p) => p.id === model?.providerId)?.models.find((m) => m.id === model?.model);
  const empty = !value.trim();
  const failedUploads = uploads.filter((item) => item.state === "failed").length;
  const attachmentStatus = failedUploads > 0 ? `${failedUploads} 个附件上传失败 · 发送前请重试或移除`
    : recognizing > 0 ? "正在识别工作簿，暂不能发送"
    : workbooks.length > 0 ? "先处理已识别的工作簿，再发送"
    : uploads.length > 0 ? `${uploads.length} 个附件未完成上传` : "";
  const attachmentDescription = attachmentStatus ? attachmentStatusId : undefined;
  const showSend = !stopping && (!running || !empty || sending);
  const placeholder = disabled ? "添加模型服务后就能派活" : running ? "排在这一步之后，Ctrl+Enter 立即插话" : PLACEHOLDERS[mode];
  const ModeIcon = MODES.find((m) => m.mode === mode)?.icon ?? Hammer;
  const items = mentionItems(ws);
  const byValue = new Map(items.map((item) => [item.value, item]));

  async function submit(interrupt: boolean) {
    if (empty || sendInFlight.current || disabled || stopping ||
      files.discarded || files.getSnapshot().items.length > 0 || recognizingRef.current > 0 || workbooks.length > 0) return;
    sendInFlight.current = true;
    setSending(true);
    const sent = await onSend({
      text: value.trim(),
      mentions: mentionReferences(mentions),
      focus: focusOn,
      attachments: files.receipts(),
    }, interrupt);
    // 换了对话这个输入框就卸下了，不能去清新对话的输入。
    if (!mounted.current) return;
    sendInFlight.current = false;
    setSending(false);
    if (sent) {
      onValue("");
      setMentions([]);
      files.changeReceipts(() => []);
    }
  }

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (mentionOpen || e.nativeEvent.isComposing) return;
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void submit(running && (e.ctrlKey || e.metaKey));
    } else if (e.key === "Escape" && running) {
      onStop();
    }
  }

  async function upload(entries: UploadItem[], trigger?: HTMLButtonElement) {
    let cid: string;
    try {
      cid = files.conversationId ?? await ensureConversation();
      bindAttachmentDraft(files, cid);
    } catch (error) {
      const ids = new Set(entries.map(({ id }) => id));
      files.change((list) => list.map((item) => ids.has(item.id)
        ? { ...item, state: "failed", error: errorText(error) } : item));
      return;
    }
    for (const { id, file } of entries) {
      if (files.discarded) return;
      files.change((list) => list.map((item) => item.id === id ? { ...item, state: "uploading" } : item));
      try {
        const receipt = await uploadAttachment(cid, file);
        if (mounted.current && document.activeElement === trigger) inputRef.current?.focus({ preventScroll: true });
        files.complete(id, receipt);
      } catch (error) {
        files.change((list) => list.map((item) => item.id === id
          ? { ...item, state: "failed", error: errorText(error) } : item));
      }
    }
  }

  async function stage(selection: File[]) {
    if (!selection.length || disabled || sendInFlight.current || !mounted.current || files.discarded) return;
    await upload(files.enqueue(selection));
  }

  function retry(id: number, trigger: HTMLButtonElement) {
    const item = files.getSnapshot().items.find((entry) => entry.id === id && entry.state === "failed");
    if (!item || disabled || sendInFlight.current) return;
    files.change((list) => list.map((entry) => entry.id === id
      ? { ...entry, state: "queued", error: undefined, retry: true } : entry));
    void upload([item], trigger);
  }

  /** 成品 SOP 不直接作为附件，先在横幅里选要做什么；识别不出（含打不开）的工作簿和其他文件照旧上传。 */
  async function receive(files: File[]) {
    if (sendInFlight.current) return;
    const books = files.filter((file) => WORKBOOK.test(file.name));
    const plain = files.filter((file) => !WORKBOOK.test(file.name));
    recognizingRef.current += books.length;
    setRecognizing(recognizingRef.current);
    for (const file of books) {
      const sop = await recognizeWorkbook(file).then(({ sheets }) => sheets.some((sheet) => sheet.sop), () => false);
      if (sop) setWorkbooks((list) => [...list, file]);
      else plain.push(file);
    }
    recognizingRef.current -= books.length;
    setRecognizing(recognizingRef.current);
    await stage(plain);
  }

  const dismiss = (file: File) => setWorkbooks((list) => list.filter((item) => item !== file));

  async function act(file: File, action: () => Promise<void>) {
    setActing(true);
    const done = await run(action);
    setActing(false);
    if (done) dismiss(file);
  }

  const dragHandlers = {
    onDragEnter: (e: DragEvent) => {
      if (!e.dataTransfer.types.includes("Files")) return;
      e.preventDefault();
      dragDepth.current += 1;
      setDragging(true);
    },
    onDragOver: (e: DragEvent) => {
      if (dragging) e.preventDefault();
    },
    onDragLeave: () => {
      dragDepth.current = Math.max(0, dragDepth.current - 1);
      if (dragDepth.current === 0) setDragging(false);
    },
    onDrop: (e: DragEvent) => {
      if (!dragging) return;
      e.preventDefault();
      dragDepth.current = 0;
      setDragging(false);
      void receive([...e.dataTransfer.files]);
    },
  };

  const header = focusOn || attachments.length > 0 || uploads.length > 0 || recognizing > 0;

  return (
    <div data-slot="composer" className="relative flex flex-col gap-2" {...dragHandlers}>
      {ledger}
      {alert}
      {workbooks.map((file, index) => (
        <div role="status" key={`${index}:${file.name}`}
          className="flex flex-wrap items-center gap-2 rounded-lg border bg-card px-3 py-2 text-sm">
          <FileSpreadsheet className="size-4 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate font-medium">{file.name}</span>
          <Button size="sm" variant="outline" disabled={acting} onClick={() => void act(file, async () => {
            const draft = await createLayoutDraft(file);
            navigate({ page: "layout", draftId: draft.id });
          })}>抽取版式</Button>
          {projectId !== undefined && (
            <Button size="sm" variant="outline" disabled={acting} onClick={() => void act(file, async () => {
              const revision = await uploadRevision(projectId, file);
              announceWrites([]);
              navigate({ page: "review", revision: revision.number });
            })}>回传复审</Button>
          )}
          <Button size="sm" variant="outline" disabled={acting || disabled} onClick={() => {
            dismiss(file);
            void stage([file]);
          }}>作为附件</Button>
          <Button size="icon-xs" variant="ghost" aria-label={`关闭 ${file.name}`} onClick={() => dismiss(file)}>
            <X />
          </Button>
        </div>
      ))}
      <InputGroup className="rounded-xl bg-background shadow-xs">
        {header && (
          <InputGroupAddon align="block-start" className="flex-wrap gap-1.5">
            {focusOn && (
              <Badge variant="outline" className="h-6 gap-1 pr-0.5 font-normal text-muted-foreground">
                <FileText />
                {focusLabel(ws, focusOn)}
                <Button size="icon-xs" variant="ghost" className="size-5 rounded-full" aria-label="去掉焦点"
                  onClick={() => setDismissed(focusKey)}>
                  <X />
                </Button>
              </Badge>
            )}
            {(attachments.length > 0 || recognizing > 0) && (
              <AttachmentGroup className="w-full gap-2">
                {attachments.map((file) => (
                  <Attachment key={file.id} size="xs">
                    <AttachmentMedia><FileSpreadsheet /></AttachmentMedia>
                    <AttachmentContent>
                      <AttachmentTitle>{file.name}</AttachmentTitle>
                      <AttachmentDescription>{`已上传 · ${formatBytes(file.bytes)}`}</AttachmentDescription>
                    </AttachmentContent>
                    <AttachmentActions>
                      <AttachmentAction aria-label={`移除 ${file.name}`}
                        onClick={() => {
                          files.changeReceipts((list) => list.filter((f) => f.id !== file.id));
                          inputRef.current?.focus({ preventScroll: true });
                        }}>
                        <X />
                      </AttachmentAction>
                    </AttachmentActions>
                  </Attachment>
                ))}
                {recognizing > 0 && (
                  <Attachment size="xs" state="processing">
                    <AttachmentMedia><Spinner /></AttachmentMedia>
                    <AttachmentContent><AttachmentTitle>{`正在识别 ${recognizing} 个工作簿`}</AttachmentTitle></AttachmentContent>
                  </Attachment>
                )}
              </AttachmentGroup>
            )}
            {uploads.length > 0 && (
              <div role="list" aria-label="待完成的附件" className="flex max-h-44 w-full min-w-0 flex-col gap-1.5 overflow-y-auto p-0.5">
                {uploads.map(({ id, file, state, error, retry: retrying }) => (
                  <Attachment key={id} role="listitem" size="xs" state={state === "failed" ? "error" : state === "queued" ? "idle" : "uploading"}
                    className="w-full flex-nowrap">
                    <AttachmentMedia aria-hidden="true">
                      {state === "failed" ? <TriangleAlert /> : state === "uploading" ? <Spinner /> : <FileText />}
                    </AttachmentMedia>
                    <AttachmentContent>
                      <AttachmentTitle title={file.name} className="font-mono">{file.name}</AttachmentTitle>
                      <AttachmentDescription className="whitespace-normal wrap-anywhere"
                        role={state === "failed" ? "alert" : "status"}>
                        {state === "failed" ? `上传失败：${error}` : state === "uploading" ? "正在上传" : "等待上传"}
                      </AttachmentDescription>
                    </AttachmentContent>
                    {(retrying || state === "failed") && (
                      <AttachmentActions>
                        <AttachmentAction size="xs" aria-label={`重试 ${file.name}`}
                          aria-disabled={state !== "failed" || disabled} onClick={(event) => retry(id, event.currentTarget)}>
                          重试
                        </AttachmentAction>
                        {state === "failed" && (
                          <AttachmentAction aria-label={`移除 ${file.name}`} onClick={() => {
                            files.change((list) => list.filter((item) => item.id !== id));
                            inputRef.current?.focus({ preventScroll: true });
                          }}><X /></AttachmentAction>
                        )}
                      </AttachmentActions>
                    )}
                  </Attachment>
                ))}
              </div>
            )}
          </InputGroupAddon>
        )}
        <Mention trigger="@" value={mentions} onValueChange={setMentions} inputValue={value} onInputValueChange={onValue}
          open={mentionOpen} onOpenChange={setMentionOpen} disabled={disabled} className="w-full"
          onFilter={(options, term) => {
            const q = term.toLowerCase();
            return options.filter((option) => {
              const item = byValue.get(option);
              return item !== undefined && `${item.label} ${item.detail}`.toLowerCase().includes(q);
            });
          }}>
          <MentionInput asChild className="max-h-60 min-h-11 rounded-none border-0 bg-transparent px-3 pt-3 pb-2 focus-visible:ring-0">
            <InputGroupTextarea ref={inputRef} rows={1} value={value} placeholder={placeholder} aria-label="消息"
              aria-labelledby={undefined} aria-describedby={attachmentDescription} onKeyDown={onKeyDown} />
          </MentionInput>
          <MentionContent className="max-h-72 w-80 overflow-y-auto">
            {items.map((item) => (
              <MentionItem key={item.value} value={item.value} label={item.label}>
                <code className="font-mono text-xs">{item.label}</code>
                <span className="min-w-0 flex-1 truncate text-muted-foreground">{item.detail}</span>
                <span className="text-xs text-muted-foreground">{item.group}</span>
              </MentionItem>
            ))}
          </MentionContent>
        </Mention>
        <p id={attachmentStatusId} role="status" data-failed={failedUploads > 0}
          className="mb-1 self-stretch wrap-anywhere px-3 text-xs leading-4 text-muted-foreground empty:sr-only data-[failed=true]:text-destructive">
          {attachmentStatus}
        </p>
        <InputGroupAddon align="block-end" className="gap-1">
          <Tooltip>
            <TooltipTrigger asChild>
              <InputGroupButton size="icon-xs" aria-label="添加文件" disabled={disabled || sending}
                onClick={() => fileInput.current?.click()}>
                <Paperclip />
              </InputGroupButton>
            </TooltipTrigger>
            <TooltipContent>添加文件</TooltipContent>
          </Tooltip>
          <input ref={fileInput} type="file" multiple hidden aria-label="添加文件" onChange={(e) => {
            const files = [...(e.currentTarget.files ?? [])];
            e.currentTarget.value = "";
            void receive(files);
          }} />
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <InputGroupButton aria-label={`模式：${modeLabels[mode]}`} disabled={disabled}>
                <ModeIcon />{modeLabels[mode]}<ChevronDown className="text-muted-foreground" />
              </InputGroupButton>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start" className="w-36">
              {MODES.map(({ mode: m, icon: C }) => (
                <DropdownMenuItem key={m} onSelect={() => onMode(m)}>
                  <C />{modeLabels[m]}
                  {m === mode && <Check className="ml-auto" />}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <InputGroupButton aria-label={`模型：${model?.model ?? "未选择"}`} disabled={disabled} className="min-w-0">
                {spec?.vision && <Eye aria-label="能读图" />}
                <span className="truncate">{model?.model ?? "未配置模型"}</span>
                <ChevronDown className="text-muted-foreground" />
              </InputGroupButton>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start" className="max-h-80 min-w-56">
              {providers.map((provider) => (
                <DropdownMenuGroup key={provider.id}>
                  <DropdownMenuLabel>{provider.name}</DropdownMenuLabel>
                  {provider.models.map((m) => (
                    <DropdownMenuItem key={m.id} onSelect={() => onModel({ providerId: provider.id, model: m.id })}>
                      <span className="truncate">{m.id}</span>
                      <span className="ml-auto flex items-center gap-1.5">
                        {m.vision && <Eye aria-label="能读图" className="text-muted-foreground" />}
                        {provider.id === model?.providerId && m.id === model.model && <Check />}
                      </span>
                    </DropdownMenuItem>
                  ))}
                </DropdownMenuGroup>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
          <div className="ml-auto flex shrink-0 items-center gap-1">
            {running && (stopping ? (
              <Button size="icon-sm" variant="secondary" aria-label="正在停止" aria-disabled
                className="rounded-full aria-disabled:pointer-events-none aria-disabled:opacity-50">
                <Spinner />
              </Button>
            ) : (
              <Button size="icon-sm" variant="secondary" className="rounded-full" aria-label="停止" onClick={onStop}>
                <Square className="fill-current" />
              </Button>
            ))}
            {showSend && (
              // 用 aria-disabled：InputGroup 里有任何 :disabled 子元素，整个输入框都会变灰。
              <Button size="icon-sm" className="rounded-full aria-disabled:pointer-events-none aria-disabled:opacity-50"
                aria-label="发送" aria-describedby={attachmentDescription}
                aria-disabled={empty || sending || disabled || !!attachmentStatus} onClick={() => void submit(false)}>
                {sending ? <Spinner /> : <ArrowUp />}
              </Button>
            )}
          </div>
        </InputGroupAddon>
      </InputGroup>
      {dragging && (
        <div aria-hidden="true"
          className="pointer-events-none absolute inset-0 z-20 flex flex-col items-center justify-center gap-1 rounded-xl border-2 border-dashed border-primary bg-primary-soft/95 text-primary">
          <FileUp className="size-6" />
          <p className="font-medium">松开以添加</p>
          <span className="text-xs">路线 / BOM / STEP / 成品 SOP</span>
        </div>
      )}
    </div>
  );
}
