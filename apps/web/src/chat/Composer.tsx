import {
  ArrowUp, Check, ChevronDown, Eye, FileSpreadsheet, FileText, FileUp, Hammer, ListTodo, MessageCircle, Paperclip, Square, X, Zap,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type DragEvent, type KeyboardEvent, type ReactNode, type RefObject } from "react";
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
import { createLayoutDraft, recognizeWorkbook, uploadRevision } from "../lib/api";
import { announceWrites, uploadAttachment } from "../lib/chat";
import { formatBytes } from "../lib/labels";
import { navigate, type Route } from "../lib/route";
import type { Attachment as AttachmentFile } from "../model/Attachment";
import type { ChatMode } from "../model/ChatMode";
import type { ChatSettings } from "../model/ChatSettings";
import type { ModelRef } from "../model/ModelRef";
import type { Reference } from "../model/Reference";
import type { UserMessage } from "../model/UserMessage";
import { focusLabel, mentionItems, mentionReferences, modeLabels, type Workspace } from "./labels";
import { usableModels } from "./useChatSettings";
import { controlPending, type ControlPhase } from "./useControlRequest";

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
  ws, projectId, focus, settings, mode, model, onMode, onModel, running, disabled, value, onValue, inputRef, pickRef, ledger,
  alert, ensureConversation, onSend, onStop, stopPhase = "idle", restoreRef, run, onNavigate = navigate,
}: {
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
  stopPhase?: ControlPhase;
  restoreRef?: RefObject<((text: string) => boolean) | null>;
  run: (action: () => Promise<unknown>) => Promise<boolean>;
  onNavigate?: (route: Route) => void;
}) {
  const [mentions, setMentions] = useState<string[]>([]);
  const [mentionOpen, setMentionOpen] = useState(false);
  const [attachments, setAttachments] = useState<AttachmentFile[]>([]);
  const [uploading, setUploading] = useState(0);
  const [sending, setSending] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [dismissed, setDismissed] = useState("");
  const [workbooks, setWorkbooks] = useState<File[]>([]);
  const [recognizing, setRecognizing] = useState(0);
  const [acting, setActing] = useState(false);
  const dragDepth = useRef(0);
  const sendingNow = useRef(false);
  const latestValue = useRef(value);
  latestValue.current = value;
  const fileInput = useRef<HTMLInputElement>(null);
  const mounted = useRef(true);
  const stopFocused = useRef(false);
  useLayoutEffect(() => {
    if (running || !stopFocused.current) return;
    stopFocused.current = false;
    if (document.activeElement === document.body) inputRef.current?.focus();
  }, [running, inputRef]);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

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
  const preparing = Boolean(uploading || recognizing);
  const stopping = running && controlPending(stopPhase);
  const actionDisabled = empty || sending || disabled || preparing || stopping;
  useImperativeHandle(restoreRef, () => (text: string) => {
    if (value.trim() || mentions.length || attachments.length || workbooks.length || preparing || sendingNow.current || acting || running || disabled) return false;
    onValue(text);
    inputRef.current?.focus();
    return true;
  }, [value, mentions.length, attachments.length, workbooks.length, preparing, acting, running, disabled, onValue, inputRef]);
  const placeholder = disabled ? "对话暂不可用" : stopping ? "等待本轮停止，可以先编辑草稿" : running ? "输入后可排队发送或立即插话" : PLACEHOLDERS[mode];
  const ModeIcon = MODES.find((m) => m.mode === mode)?.icon ?? Hammer;
  const items = mentionItems(ws);
  const byValue = new Map(items.map((item) => [item.value, item]));

  async function submit(interrupt: boolean) {
    if (actionDisabled || sendingNow.current) return;
    sendingNow.current = true;
    setSending(true);
    const sent = await onSend({
      text: value.trim(),
      mentions: mentionReferences(mentions),
      focus: focusOn,
      attachments,
    }, interrupt);
    sendingNow.current = false;
    // 换了对话这个输入框就卸下了，不能去清新对话的输入。
    if (!mounted.current) return;
    setSending(false);
    if (sent) {
      if (latestValue.current === value) {
        onValue("");
        setMentions([]);
      }
      const sentIds = new Set(attachments.map(({ id }) => id));
      setAttachments((previous) => previous.filter(({ id }) => !sentIds.has(id)));
    }
  }

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (mentionOpen || e.nativeEvent.isComposing) return;
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void submit(running && (e.ctrlKey || e.metaKey));
    }
  }

  async function upload(files: File[]) {
    if (!files.length || disabled) return;
    let remaining = files.length;
    setUploading((n) => n + files.length);
    try {
      await run(async () => {
        const cid = await ensureConversation();
        for (const file of files) {
          const attachment = await uploadAttachment(cid, file);
          setAttachments((list) => [...list, attachment]);
          remaining -= 1;
          setUploading((n) => n - 1);
        }
      });
    } finally {
      setUploading((n) => n - remaining);
    }
  }

  /** 成品 SOP 不直接作为附件，先在横幅里选要做什么；识别不出（含打不开）的工作簿和其他文件照旧上传。 */
  async function receive(files: File[]) {
    if (disabled) return;
    const books = files.filter((file) => WORKBOOK.test(file.name));
    const plain = files.filter((file) => !WORKBOOK.test(file.name));
    setRecognizing((n) => n + books.length);
    for (const file of books) {
      const sop = await recognizeWorkbook(file).then(({ sheets }) => sheets.some((sheet) => sheet.sop), () => false);
      if (sop) setWorkbooks((list) => [...list, file]);
      else plain.push(file);
    }
    setRecognizing((n) => n - books.length);
    await upload(plain);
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

  const header = focusOn || attachments.length > 0 || uploading > 0 || recognizing > 0;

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
            onNavigate({ page: "layout", draftId: draft.id });
          })}>抽取版式</Button>
          {projectId !== undefined && (
            <Button size="sm" variant="outline" disabled={acting} onClick={() => void act(file, async () => {
              const revision = await uploadRevision(projectId, file);
              announceWrites([]);
              onNavigate({ page: "review", revision: revision.number });
            })}>回传复审</Button>
          )}
          <Button size="sm" variant="outline" disabled={acting || disabled} onClick={() => {
            dismiss(file);
            void upload([file]);
          }}>作为附件</Button>
          <Button size="icon-xs" variant="ghost" aria-label={`关闭 ${file.name}`} onClick={() => dismiss(file)}>
            <X />
          </Button>
        </div>
      ))}
      <InputGroup className="rounded-lg bg-background">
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
            {(attachments.length > 0 || uploading > 0 || recognizing > 0) && (
              <AttachmentGroup className="w-full gap-2">
                {attachments.map((file) => (
                  <Attachment key={file.id} size="xs">
                    <AttachmentMedia><FileSpreadsheet /></AttachmentMedia>
                    <AttachmentContent>
                      <AttachmentTitle>{file.name}</AttachmentTitle>
                      <AttachmentDescription>{formatBytes(file.bytes)}</AttachmentDescription>
                    </AttachmentContent>
                    <AttachmentActions>
                      <AttachmentAction aria-label={`移除 ${file.name}`}
                        onClick={() => setAttachments((list) => list.filter((f) => f.id !== file.id))}>
                        <X />
                      </AttachmentAction>
                    </AttachmentActions>
                  </Attachment>
                ))}
                {uploading > 0 && (
                  <Attachment size="xs" state="uploading">
                    <AttachmentMedia><Spinner /></AttachmentMedia>
                    <AttachmentContent><AttachmentTitle>{`正在上传 ${uploading} 个文件`}</AttachmentTitle></AttachmentContent>
                  </Attachment>
                )}
                {recognizing > 0 && (
                  <Attachment size="xs" state="processing">
                    <AttachmentMedia><Spinner /></AttachmentMedia>
                    <AttachmentContent><AttachmentTitle>{`正在识别 ${recognizing} 个工作簿`}</AttachmentTitle></AttachmentContent>
                  </Attachment>
                )}
              </AttachmentGroup>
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
              aria-labelledby={undefined} onKeyDown={onKeyDown} />
          </MentionInput>
          <MentionContent className="max-h-72 w-80 max-w-[calc(100vw-2rem)] overflow-y-auto">
            {items.map((item) => (
              <MentionItem key={item.value} value={item.value} label={item.label}>
                <code className="font-mono text-xs">{item.label}</code>
                <span className="min-w-0 flex-1 truncate text-muted-foreground">{item.detail}</span>
                <span className="text-xs text-muted-foreground">{item.group}</span>
              </MentionItem>
            ))}
          </MentionContent>
        </Mention>
        <InputGroupAddon align="block-end" className="min-w-0 flex-wrap justify-start gap-1">
          <Tooltip>
            <TooltipTrigger asChild>
              <InputGroupButton size="icon-xs" aria-label="添加文件" disabled={disabled}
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
              <DropdownMenuGroup>
              {MODES.map(({ mode: m, icon: C }) => (
                <DropdownMenuItem key={m} onSelect={() => onMode(m)}>
                  <C />{modeLabels[m]}
                  {m === mode && <Check className="ml-auto" />}
                </DropdownMenuItem>
              ))}
              </DropdownMenuGroup>
            </DropdownMenuContent>
          </DropdownMenu>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <InputGroupButton aria-label={`模型：${model?.model ?? "未选择"}`} disabled={disabled} className="min-w-0 max-w-28 @min-[34rem]/agent:max-w-44">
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
            {running && <>
              <Tooltip>
                <TooltipTrigger asChild><Button size="icon-sm" variant="ghost" aria-label="停止本轮" aria-disabled={stopping}
                  className="aria-disabled:opacity-50"
                  onFocus={() => { stopFocused.current = true; }}
                  onBlur={(event) => { if (event.relatedTarget) stopFocused.current = false; }}
                  onClick={() => { if (!stopping) onStop(); }}>
                  {stopping ? <Spinner aria-hidden="true" className="motion-reduce:animate-none" /> : <Square />}
                </Button></TooltipTrigger>
                <TooltipContent>{stopping ? "等待 Studio 确认停止" : "停止本轮"}</TooltipContent>
              </Tooltip>
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button size="icon-sm" variant="outline" aria-label="立即插话" aria-disabled={actionDisabled}
                    className="aria-disabled:opacity-50" onClick={() => void submit(true)}><Zap /></Button>
                </TooltipTrigger>
                <TooltipContent>立即插话 · Ctrl+Enter</TooltipContent>
              </Tooltip>
            </>}
            <Tooltip>
              <TooltipTrigger asChild>
                <Button size="icon-sm" className="rounded-full aria-disabled:opacity-50" aria-label={running ? "排队发送" : "发送"}
                  aria-disabled={actionDisabled} onClick={() => void submit(false)}>
                  {sending ? <Spinner /> : <ArrowUp />}
                </Button>
              </TooltipTrigger>
              <TooltipContent>{running ? "排队发送 · Enter" : "发送 · Enter"}</TooltipContent>
            </Tooltip>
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
