import {
  ArrowUp, Brain, Check, ChevronDown, FileUp, Hammer, ListTodo, MessageCircle, Paperclip, PencilLine, Square, SquareSlash, X, Zap,
  type LucideIcon,
} from "lucide-react";
import { useCallback, useEffect, useId, useImperativeHandle, useLayoutEffect, useRef, useState, useSyncExternalStore, type ClipboardEvent, type DragEvent, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupTextarea } from "@/components/ui/input-group";
import { Kbd } from "@/components/ui/kbd";
import { Mention, MentionContent, MentionInput, MentionItem } from "@/components/ui/mention";
import { Spinner } from "@/components/ui/spinner";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { WorkbenchStatus, type WorkbenchTone } from "@/components/workbench";
import { ApiError, createLayoutDraft, errorText, recognizeWorkbook, uploadRevision } from "../lib/api";
import { announceWrites, uploadAttachment, type ExtendedChatSettings, type ExtendedModelSpec, type ReasoningEffort } from "../lib/chat";
import { formatTokens } from "../pages/settings/providers";
import { navigate, type Route } from "../lib/route";
import { usePromptTemplates, useSendKeyPreference } from "../lib/preferences";
import type { Attachment as AttachmentFile } from "../model/Attachment";
import { attachmentDraft, bindAttachmentDraft } from "./attachmentDraft";
import { readDraft, saveDraft } from "./drafts";
import type { ChatMode } from "../model/ChatMode";
import type { ChatSettings } from "../model/ChatSettings";
import type { ModelRef } from "../model/ModelRef";
import type { Reference } from "../model/Reference";
import type { UserMessage } from "../model/UserMessage";
import { focusLabel, mentionItems, mentionReferences, modeLabels, referenceKey, type Workspace } from "./labels";
import type { PromptStarter } from "./ChatStarters";
import { DraftAttachments, type DraftFile, type FileAction } from "./DraftAttachments";
import { DraftReferences } from "./DraftReferences";
import { ModelPicker } from "./ModelPicker";
import { controlPending, type ControlPhase } from "./useControlRequest";

const MODES: { mode: ChatMode; icon: LucideIcon }[] = [
  { mode: "dispatch", icon: Hammer },
  { mode: "plan", icon: ListTodo },
  { mode: "ask", icon: MessageCircle },
];
const NEXT_MODE: Record<ChatMode, ChatMode> = { dispatch: "plan", plan: "ask", ask: "dispatch" };

function pasteStamp(at: Date) {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${at.getFullYear()}${pad(at.getMonth() + 1)}${pad(at.getDate())}-${pad(at.getHours())}${pad(at.getMinutes())}${pad(at.getSeconds())}`;
}

function pasteExtension(type: string) {
  const known: Record<string, string> = {
    "image/png": "png", "image/jpeg": "jpg", "image/webp": "webp", "image/gif": "gif", "image/svg+xml": "svg",
  };
  if (known[type]) return known[type];
  return type.split("/")[1]?.split(/[+;]/)[0]?.replace(/[^a-z0-9]/gi, "").toLowerCase() || "bin";
}

const PLACEHOLDERS: Record<ChatMode, string> = {
  dispatch: "描述编制要求，@ 引用工序、零件或页面",
  plan: "说要做什么，先出计划给你确认",
  ask: "问点什么，@ 引用工序、零件或页面",
};

const WORKBOOK = /\.xlsx$/i;
const NO_MENTIONS: string[] = [];
const SEND_ACTION_CLASS = "h-8 shrink-0 gap-1.5 rounded-lg px-3 text-xs aria-disabled:opacity-50";
const EFFORTS: { value: ReasoningEffort; label: string }[] = [
  { value: "low", label: "低" },
  { value: "medium", label: "中" },
  { value: "high", label: "高" },
];

function findModelSpec(settings: ChatSettings | undefined, model: ModelRef | undefined): ExtendedModelSpec | undefined {
  if (!settings || !model) return undefined;
  const provider = (settings as ExtendedChatSettings).providers.find((item) => item.id === model.providerId);
  return provider?.models.find((spec) => spec.id === model.model);
}

function ContextRing({ settings, model, tokens }: { settings?: ChatSettings; model?: ModelRef; tokens: number }) {
  const spec = findModelSpec(settings, model);
  if (!spec || !(spec.contextWindow > 0)) return null;
  const ratio = Math.max(0, Math.min(1, tokens / spec.contextWindow));
  const percent = Math.round(ratio * 100);
  const radius = 7;
  const circumference = 2 * Math.PI * radius;
  const summary = [
    `上下文 ${formatTokens(spec.contextWindow)}`,
    `最大输出 ${formatTokens(spec.maxOutputTokens)}`,
    spec.vision ? "支持读图" : "不支持读图",
    spec.reasoning ? "支持推理" : "不启用推理",
    spec.temperature !== undefined ? `温度 ${spec.temperature}` : undefined,
  ].filter((item): item is string => Boolean(item)).join(" · ");
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button type="button" aria-label={`上下文用量 ${percent}%`}
          className="flex size-7 shrink-0 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50">
          <svg viewBox="0 0 20 20" aria-hidden="true" className="size-4 -rotate-90">
            <circle cx="10" cy="10" r={radius} fill="none" stroke="currentColor" strokeWidth="2" className="text-border" />
            <circle cx="10" cy="10" r={radius} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round"
              strokeDasharray={circumference} strokeDashoffset={circumference * (1 - ratio)}
              className={percent >= 80 ? "text-warning" : "text-primary"} />
          </svg>
        </button>
      </TooltipTrigger>
      <TooltipContent side="top" className="max-w-72 whitespace-normal">{summary}</TooltipContent>
    </Tooltip>
  );
}

export function Composer({
  draftKey, draftProjectId, ws, projectId, focus, settings, mode, model, onMode, onModel, running, interruptTarget, disabled, value, onValue, inputRef, pickRef, ledger,
  alert, ensureConversation, onSend, onStop, stopPhase = "idle", restoreRef, onNavigate = navigate,
  attachmentsDisabled = false, workbookOnly = false, modelUnavailable = false, stillActive = () => true, commands = [],
  contextTokens, dropFilesRef, onReasoningEffort,
}: {
  /** 这段输入所属的对话；还没建出来时为空。没发出的引用按它记着。 */
  draftKey?: string;
  draftProjectId?: string;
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
  /** 公开事件确认仍在进行的这一轮；不跨连接或轮次沿用插话意图。 */
  interruptTarget?: string;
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
  onSend: (message: UserMessage, interrupt: boolean, stillAllowed?: () => boolean) => Promise<boolean>;
  onStop: () => void;
  stopPhase?: ControlPhase;
  restoreRef?: RefObject<((text: string) => boolean) | null>;
  attachmentsDisabled?: boolean;
  /** 模型未配置时，工程师仍可从本地 XLSX 抽取版式。 */
  workbookOnly?: boolean;
  /** 当前选择无法投递；文字、文件草稿和模型切换仍可编辑。 */
  modelUnavailable?: boolean;
  stillActive?: () => boolean;
  onNavigate?: (route: Route) => void;
  /** 空输入框里键入 / 时列出的派活模板，选中只填入输入框。 */
  commands?: PromptStarter[];
  /** 当前对话约占用的上下文 token，用于显示上下文环。 */
  contextTokens?: number;
  /** 对话面板把落到输入框外的文件转进来。 */
  dropFilesRef?: RefObject<((files: File[]) => void) | null>;
  /** 当前模型支持推理时，切换思考强度。 */
  onReasoningEffort?: (effort: ReasoningEffort) => void;
}) {
  const statusId = useId();
  const { sendKey } = useSendKeyPreference();
  const { templates: promptTemplates } = usePromptTemplates();
  const modelSpec = findModelSpec(settings, model);
  const mentionProject = ws?.project.id === ws?.projectId ? ws?.projectId : undefined;
  const [selection, setSelection] = useState<{ projectId?: string; ids: string[] }>(
    () => ({ projectId: mentionProject, ids: readDraft(draftKey, draftProjectId).mentions }));
  const mentions = mentionProject && selection.projectId === mentionProject ? selection.ids : NO_MENTIONS;
  function setMentions(ids: string[]) {
    if (!mentionProject) return;
    setSelection({ projectId: mentionProject, ids });
  }
  const [mentionOpen, setMentionOpen] = useState(false);
  const [commandsOpen, setCommandsOpen] = useState(false);
  // 已有对话的待发文件按对话留在本标签页，换对话再回来仍在。
  const [draftFiles] = useState(() => attachmentDraft(draftKey));
  const files = useSyncExternalStore(draftFiles.subscribe, draftFiles.getSnapshot);
  const setFiles = draftFiles.change;
  const [fileAction, setFileAction] = useState<{ id: number; action: FileAction }>();
  const [sending, setSending] = useState(false);
  const [deliveryNotice, setDeliveryNotice] = useState("");
  const [submissionUnconfirmed, setSubmissionUnconfirmed] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [dismissed, setDismissed] = useState("");
  const fileBusy = useRef(false);
  const composing = useRef(false);
  const attachmentsBlocked = useRef(attachmentsDisabled);
  attachmentsBlocked.current = attachmentsDisabled;
  const canPick = useRef(false);
  canPick.current = (!disabled || workbookOnly) && !attachmentsDisabled;
  const dragDepth = useRef(0);
  const sendingNow = useRef(false);
  const latestValue = useRef(value);
  latestValue.current = value;
  const fileInput = useRef<HTMLInputElement>(null);
  const mounted = useRef(true);
  const removedRunningAction = useRef<HTMLButtonElement | null>(null);
  const onRunningActionRef = useCallback((button: HTMLButtonElement | null) => {
    if (!button) return;
    return () => {
      // React detaches the ref before removing the node. Read actual focus, not the last focus event.
      if (document.activeElement === button) removedRunningAction.current = button;
    };
  }, []);
  // 停止已在执行的轮次时，不让刚完成上传的跟进消息自动排队。
  const stopEpoch = useRef(0);
  const interruptScope = useRef({ target: interruptTarget, epoch: 0 });
  useLayoutEffect(() => {
    const previous = interruptScope.current;
    if (previous.target !== interruptTarget) {
      interruptScope.current = { target: interruptTarget, epoch: previous.epoch + 1 };
    }
  }, [interruptTarget]);
  useLayoutEffect(() => {
    const previous = removedRunningAction.current;
    removedRunningAction.current = null;
    if (running || !previous || previous.isConnected || document.activeElement !== document.body || !stillActive()) return;
    const input = inputRef.current;
    if (input?.isConnected && !input.closest("[hidden], [inert]") && input.checkVisibility?.({ visibilityProperty: true }) !== false) {
      input.focus({ preventScroll: true });
    }
  });
  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => saveDraft(draftKey, { mentions }, draftProjectId), [draftKey, mentions, draftProjectId]);

  useEffect(() => {
    if (!pickRef) return;
    pickRef.current = () => { if (canPick.current && !fileBusy.current && !sendingNow.current) fileInput.current?.click(); };
    return () => {
      pickRef.current = null;
    };
  }, [pickRef]);

  const focusKey = focus ? JSON.stringify([mentionProject, focus]) : "";
  const empty = !value.trim();
  const preparing = Boolean(fileAction);
  const workbookLocked = (disabled && !workbookOnly) || attachmentsDisabled || preparing || sending;
  const filesLocked = disabled || workbookLocked;
  const unchecked = files.some(({ kind }) => kind === "unchecked");
  const undecided = files.some(({ kind }) => kind === "finished");
  const fileBlocker = preparing || unchecked || undecided ? statusId : undefined;
  const stopping = running && controlPending(stopPhase);
  useLayoutEffect(() => { if (stopping) stopEpoch.current += 1; }, [stopping]);
  const attachmentsOnly = empty && files.length > 0;
  const actionDisabled = (empty && !attachmentsOnly) || sending || disabled || modelUnavailable || preparing || stopping || unchecked || undecided || Boolean(files.length && attachmentsDisabled);
  const interruptDisabled = actionDisabled || empty || !interruptTarget;
  const primaryLabel = attachmentsOnly ? (running ? "排队附件" : "发送附件") : (running ? "排队发送" : "发送");
  useImperativeHandle(restoreRef, () => (text: string) => {
    if (value.trim() || mentions.length || files.length || preparing || sendingNow.current || running || disabled) return false;
    onValue(text);
    inputRef.current?.focus();
    return true;
  }, [value, mentions.length, files.length, preparing, running, disabled, onValue, inputRef]);
  useImperativeHandle(dropFilesRef, () => receive);
  const placeholder = disabled ? "对话暂不可用" : stopping ? "等待本轮停止，可以先编辑草稿" : running ? "输入后可排队发送或立即插话" : PLACEHOLDERS[mode];
  const ModeIcon = MODES.find((m) => m.mode === mode)?.icon ?? Hammer;
  const quickCommands: PromptStarter[] = [...commands];
  for (const template of promptTemplates) {
    if (!quickCommands.some((item) => item.label === template.label)) {
      quickCommands.push({ label: template.label, prompt: template.prompt });
    }
  }
  const commandMenu = quickCommands.length > 0 && !disabled;
  const sendHint = sendKey === "ctrl-enter" ? "Ctrl+Enter" : "Enter";
  // 菜单随断线或导入卸下时不走 onOpenChange；不复位的话条件恢复时会自己弹出来抢焦点。
  if (commandsOpen && !commandMenu) setCommandsOpen(false);
  const items = mentionItems(mentionProject ? ws : undefined);
  const byValue = new Map(items.map((item) => [item.value, item]));
  const focusOn = focus && dismissed !== focusKey && byValue.has(referenceKey(focus)) ? focus : undefined;
  const references = [...new Set(mentions)].flatMap((id) => {
    const item = byValue.get(id);
    return item ? [item] : [];
  });

  const inScope = () => mounted.current && stillActive();
  const ownsFiles = () => inScope() && !attachmentsBlocked.current;
  const patchFile = (id: number, patch: Partial<DraftFile>) =>
    setFiles((previous) => previous.map((entry) => entry.id === id ? { ...entry, ...patch } : entry));
  function refocus(previous?: Element | null, fromDisabled = false) {
    if (inScope() && previous instanceof HTMLButtonElement &&
      (document.activeElement === previous || (fromDisabled && document.activeElement === document.body))) inputRef.current?.focus();
  }

  async function submit(interrupt: boolean) {
    if ((interrupt ? interruptDisabled : actionDisabled) || sendingNow.current || fileBusy.current || !inScope()) return;
    const interruptAt = interruptScope.current;
    if (interrupt && !interruptAt.target) return;
    const epoch = stopEpoch.current;
    let abandoned = false;
    const allowDelivery = () => {
      if (!inScope()) return false;
      if (stopEpoch.current !== epoch) {
        abandoned = true;
        if (files.length) setDeliveryNotice("发送已中止。草稿和附件已保留。");
        return false;
      }
      if (interrupt && interruptScope.current.epoch !== interruptAt.epoch) {
        abandoned = true;
        setDeliveryNotice("当前轮次或连接已变化，未立即插话。草稿和附件已保留。");
        return false;
      }
      return true;
    };
    setDeliveryNotice("");
    setSubmissionUnconfirmed(false);
    sendingNow.current = true;
    setSending(true);
    let active: DraftFile | undefined;
    try {
      const attachments: AttachmentFile[] = [];
      if (files.length) {
        if (!ownsFiles()) return;
        active = files.find((entry) => !entry.receipt);
        const cid = active ? await ensureConversation() : undefined;
        if (cid) bindAttachmentDraft(draftFiles, cid);
        for (const entry of files) {
          if (!ownsFiles() || !allowDelivery()) return;
          if (entry.receipt) {
            attachments.push(entry.receipt);
            continue;
          }
          active = entry;
          setFileAction({ id: entry.id, action: "upload" });
          patchFile(entry.id, { error: undefined });
          const receipt = await uploadAttachment(cid!, entry.file);
          if (!ownsFiles()) return;
          patchFile(entry.id, { receipt });
          attachments.push(receipt);
        }
        active = undefined;
      }
      if (!allowDelivery() || (files.length > 0 && !ownsFiles())) return;
      const message: UserMessage = {
        text: value.trim(),
        mentions: mentionReferences(references.map(({ value }) => value)),
        focus: focusOn,
        attachments,
      };
      const sent = interrupt ? await onSend(message, true, allowDelivery) : await onSend(message, false);
      if (!inScope()) return;
      if (!sent) {
        if (!abandoned && attachments.length) setSubmissionUnconfirmed(true);
        return;
      }
      if (latestValue.current === value) {
        onValue("");
        setMentions([]);
      }
      const sentIds = new Set(files.map(({ id }) => id));
      setFiles((previous) => previous.filter(({ id }) => !sentIds.has(id)));
    } catch (error) {
      if (active && inScope()) patchFile(active.id, { error: { action: "upload", message: errorText(error) } });
    } finally {
      sendingNow.current = false;
      if (inScope()) {
        setFileAction(undefined);
        setSending(false);
      }
    }
  }

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (mentionOpen || composing.current || e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
    if (!disabled && e.key === "Tab" && e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      onMode(NEXT_MODE[mode]);
      return;
    }
    if (e.key === "/" && !value && commandMenu && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      setCommandsOpen(true);
      return;
    }
    if (e.key === "Enter") {
      const mod = e.ctrlKey || e.metaKey;
      if (sendKey === "ctrl-enter") {
        if (!mod || e.shiftKey) return;
        e.preventDefault();
        if (!e.repeat && !empty) void submit(false);
        return;
      }
      if (e.shiftKey) return;
      e.preventDefault();
      // A file-only draft is sent from the named button, not from an empty textarea.
      if (!e.repeat && !empty) void submit(running && mod);
    }
  }

  function onPaste(e: ClipboardEvent<HTMLTextAreaElement>) {
    if (workbookLocked || !ownsFiles()) return;
    const data = e.clipboardData;
    if (!data) return;
    const pasted: File[] = [];
    for (const item of Array.from(data.items ?? [])) {
      if (item.kind !== "file") continue;
      const file = item.getAsFile?.();
      if (file) pasted.push(file);
    }
    if (!pasted.length && data.files) pasted.push(...Array.from(data.files));
    if (!pasted.length) return;
    e.preventDefault();
    const at = new Date();
    const stamp = pasteStamp(at);
    receive(pasted.map((file, index) => {
      if (file.name) return file;
      const suffix = index ? `-${index + 1}` : "";
      return new File([file], `paste-${stamp}${suffix}.${pasteExtension(file.type)}`, {
        type: file.type, lastModified: at.getTime(),
      });
    }));
  }

  function receive(selection: File[]) {
    const [first] = selection;
    if (workbookLocked || !first || !ownsFiles() || sendingNow.current || fileBusy.current) return;
    if (workbookOnly && (selection.length !== 1 || !WORKBOOK.test(first.name))) return;
    const added = selection.map((file): DraftFile => ({
      id: draftFiles.nextId(), file, kind: WORKBOOK.test(file.name) ? "unchecked" : "attachment",
    }));
    setFiles((previous) => [...previous, ...added]);
  }

  function remove(id: number) {
    if (fileBusy.current || sendingNow.current) return;
    refocus(document.activeElement);
    setFiles((previous) => previous.filter((entry) => entry.id !== id));
  }

  function replaceRejectedWorkbook(id: number, file: File) {
    if (workbookLocked || fileBusy.current || sendingNow.current || !ownsFiles()) return false;
    const entry = draftFiles.getSnapshot().find((item) => item.id === id);
    if (entry?.kind !== "unchecked" || !entry.error?.replaceable) return false;
    if (!WORKBOOK.test(file.name)) {
      patchFile(id, { error: { ...entry.error, message: "请选择 .xlsx 工作簿；原附件未更换。" } });
      return false;
    }
    patchFile(id, { file, error: undefined });
    return true;
  }

  async function act(entry: DraftFile, action: "check" | "layout" | "return") {
    const locked = action === "return" ? filesLocked : workbookLocked;
    if (locked || fileBusy.current || sendingNow.current || !ownsFiles()) return;
    if (action === "return" && !projectId) return;
    const previous = document.activeElement;
    fileBusy.current = true;
    setFileAction({ id: entry.id, action: action === "check" ? "check" : "workbook" });
    patchFile(entry.id, { error: undefined });
    try {
      if (action === "check") {
        const { sheets } = await recognizeWorkbook(entry.file);
        if (!ownsFiles()) return;
        const finished = sheets.some((sheet) => sheet.sop);
        patchFile(entry.id, { kind: finished ? "finished" : "attachment" });
        refocus(previous, true);
      } else if (action === "layout") {
        const draft = await createLayoutDraft(entry.file);
        if (!ownsFiles()) return;
        setFiles((previous) => previous.filter(({ id }) => id !== entry.id));
        onNavigate({ page: "layout", draftId: draft.id });
      } else {
        const revision = await uploadRevision(projectId!, entry.file);
        if (!ownsFiles()) return;
        announceWrites([]);
        setFiles((previous) => previous.filter(({ id }) => id !== entry.id));
        onNavigate({ page: "review", revision: revision.number });
      }
    } catch (error) {
      if (!ownsFiles()) return;
      if (action === "check") {
        const rejected = error instanceof ApiError && (error.status === 400 || error.status === 413);
        patchFile(entry.id, { error: { action: "check", replaceable: rejected,
          message: rejected ? "Studio 无法检查此 XLSX。更换后请重新检查。" : "未完成 XLSX 检查，请重试。" } });
      } else {
        patchFile(entry.id, { error: { action: "workbook", message: errorText(error) } });
      }
    } finally {
      fileBusy.current = false;
      if (inScope()) setFileAction(undefined);
    }
  }

  const dragHandlers = {
    onDragEnter: (e: DragEvent) => {
      if (!e.dataTransfer.types.includes("Files")) return;
      e.preventDefault();
      dragDepth.current += 1;
      if (!workbookLocked) setDragging(true);
    },
    onDragOver: (e: DragEvent) => {
      if (e.dataTransfer.types.includes("Files")) e.preventDefault();
    },
    onDragLeave: () => {
      dragDepth.current = Math.max(0, dragDepth.current - 1);
      if (dragDepth.current === 0) setDragging(false);
    },
    onDrop: (e: DragEvent) => {
      if (!e.dataTransfer.types.includes("Files")) return;
      e.preventDefault();
      dragDepth.current = 0;
      setDragging(false);
      receive([...e.dataTransfer.files]);
    },
  };

  const header = focusOn || references.length > 0 || files.length > 0;
  const processing = fileAction?.action === "check" ? "正在检查 XLSX" : fileAction?.action === "upload" ? "正在上传附件"
    : fileAction?.action === "workbook" ? "正在处理工作簿" : sending ? "正在发送" : undefined;
  const status: { label: string; tone: WorkbenchTone } | undefined =
    processing ? { label: processing, tone: "info" }
      : stopping ? { label: "等待停止", tone: "info" }
      : disabled ? { label: "暂不可发送", tone: "neutral" }
      : files.some(({ error }) => error?.action === "upload") ? { label: "上传未确认", tone: "danger" }
      : submissionUnconfirmed && files.some(({ receipt }) => receipt) ? { label: "消息未确认", tone: "danger" }
      : unchecked ? { label: "先检查 XLSX", tone: "warning" }
      : undecided ? { label: "请选工作簿用途", tone: "warning" }
      : attachmentsOnly ? { label: "仅附件", tone: "neutral" }
      : running ? { label: "本轮进行中", tone: "info" } : undefined;

  return (
    <div data-slot="composer" className="relative flex min-w-0 flex-col gap-1.5" {...dragHandlers}>
      <div className="flex max-h-[32dvh] min-w-0 flex-col gap-1.5 overflow-y-auto overscroll-contain empty:hidden [&>*]:shrink-0">
        {ledger}
        {alert}
      </div>
      {deliveryNotice && <div className="flex items-center justify-between gap-2 rounded-md border bg-muted/35 px-2.5 py-1.5">
        <p role="status" className="min-w-0 text-xs text-muted-foreground wrap-anywhere">{deliveryNotice}</p>
        <Button size="icon-xs" variant="ghost" aria-label="关闭发送提示" onClick={() => setDeliveryNotice("")}><X /></Button>
      </div>}
      <InputGroup aria-label="Agent 输入区" className="@container/composer rounded-xl border border-border/80 bg-card shadow-[var(--shadow-composer)] transition-[border-color,box-shadow] focus-within:border-foreground/25 focus-within:ring-2 focus-within:ring-ring/15 dark:border-border dark:focus-within:border-foreground/30">
        <Mention trigger="@" value={mentions} onValueChange={setMentions} inputValue={value} onInputValueChange={onValue}
          open={mentionOpen} onOpenChange={setMentionOpen} disabled={disabled} className="w-full"
          onFilter={(options, term) => {
            const words = term.trim().toLocaleLowerCase().split(/\s+/);
            return options.filter((option) => {
              const item = byValue.get(option);
              const label = item && `${item.group} ${item.label} ${item.detail}`.toLocaleLowerCase();
              return label !== undefined && words.every((word) => label.includes(word));
            });
          }}>
          <MentionInput asChild className="max-h-[min(12rem,22dvh)] min-h-12 rounded-none border-0 bg-transparent px-4 pt-3 pb-2 text-[15px]/6 @min-[32rem]/agent:min-h-14 focus-visible:ring-0">
            <InputGroupTextarea ref={inputRef} rows={1} value={value} placeholder={placeholder} aria-label="消息"
              aria-labelledby={undefined} aria-describedby={fileBlocker} onKeyDown={onKeyDown} onPaste={onPaste}
              onCompositionStart={() => { composing.current = true; }} onCompositionEnd={() => { composing.current = false; }} />
          </MentionInput>
          <MentionContent className="max-h-72 w-80 max-w-[calc(100vw-2rem)] overflow-y-auto">
            {items.map((item) => (
              <MentionItem key={item.value} value={item.value} label={item.label} aria-label={`${item.group} · ${item.label} · ${item.detail}`}>
                <code className="min-w-0 max-w-36 truncate font-mono text-xs" title={item.label}>{item.label}</code>
                <span className="min-w-0 flex-1 truncate text-muted-foreground" title={item.detail}>{item.detail}</span>
                <span className="text-xs text-muted-foreground">{item.group}</span>
              </MentionItem>
            ))}
          </MentionContent>
        </Mention>
        {header && (
          <InputGroupAddon align="block-start" className="max-h-[min(12rem,24dvh)] min-w-0 flex-col items-start gap-2 overflow-y-auto overscroll-contain [&>*]:shrink-0">
            <DraftReferences focus={focusOn && focusLabel(ws, focusOn)} references={references}
              removeFocus={() => { setDismissed(focusKey); inputRef.current?.focus(); }}
              remove={(value) => { setMentions(mentions.filter((item) => item !== value)); inputRef.current?.focus(); }} />
            <DraftAttachments files={files} active={fileAction} locked={filesLocked} workbookLocked={workbookLocked} localLocked={preparing || sending} canReturn={Boolean(projectId)}
              check={(file) => { void act(file, "check"); }} replace={replaceRejectedWorkbook}
              workbook={(file, action) => { void act(file, action); }}
              useAsAttachment={(entry) => {
                if (fileBusy.current || sendingNow.current || !ownsFiles()) return;
                refocus(document.activeElement);
                patchFile(entry.id, { kind: "attachment", error: undefined });
              }} remove={(id) => { remove(id); inputRef.current?.focus({ preventScroll: true }); }} />
          </InputGroupAddon>
        )}
        <InputGroupAddon align="block-end" className="min-w-0 flex-wrap gap-x-1 gap-y-1 rounded-b-xl bg-transparent px-2 py-1.5 @min-[28rem]/agent:px-2.5">
          <div role="group" aria-label="附件与模型" className="flex min-w-0 flex-wrap items-center gap-0.5 @min-[28rem]/agent:gap-1">
            <Tooltip>
              <TooltipTrigger asChild>
                <InputGroupButton size="icon-sm" className="rounded-lg text-muted-foreground hover:text-foreground" aria-label="添加文件" disabled={workbookLocked}
                  onClick={() => fileInput.current?.click()}>
                  <Paperclip />
                </InputGroupButton>
              </TooltipTrigger>
              <TooltipContent>加入附件草稿</TooltipContent>
            </Tooltip>
            <input ref={fileInput} type="file" multiple={!workbookOnly} accept={workbookOnly ? ".xlsx" : undefined} hidden aria-label="添加文件" onChange={(e) => {
              const files = [...(e.currentTarget.files ?? [])];
              e.currentTarget.value = "";
              receive(files);
            }} />
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <InputGroupButton className="h-8 gap-1 rounded-lg px-2 text-xs text-foreground" aria-label={`模式：${modeLabels[mode]}`} disabled={disabled}>
                  <ModeIcon className="hidden text-primary @min-[22rem]/agent:block" />{modeLabels[mode]}<ChevronDown className="text-muted-foreground" />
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
            <ModelPicker settings={settings} model={model} disabled={disabled} onModel={onModel} />
            {modelSpec?.reasoning && onReasoningEffort && (
              <DropdownMenu>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <DropdownMenuTrigger asChild>
                      <InputGroupButton className="h-8 gap-1 rounded-lg px-2 text-xs text-foreground" aria-label="推理强度" disabled={disabled}>
                        <Brain aria-hidden="true" className="text-muted-foreground" />
                        {EFFORTS.find((effort) => effort.value === (modelSpec.reasoningEffort ?? "medium"))?.label ?? "中"}
                        <ChevronDown aria-hidden="true" className="text-muted-foreground" />
                      </InputGroupButton>
                    </DropdownMenuTrigger>
                  </TooltipTrigger>
                  <TooltipContent>推理强度</TooltipContent>
                </Tooltip>
                <DropdownMenuContent align="start" className="w-24">
                  <DropdownMenuGroup>
                    {EFFORTS.map((effort) => (
                      <DropdownMenuItem key={effort.value} onSelect={() => onReasoningEffort(effort.value)}>
                        {effort.label}
                        {(modelSpec.reasoningEffort ?? "medium") === effort.value && <Check className="ml-auto" />}
                      </DropdownMenuItem>
                    ))}
                  </DropdownMenuGroup>
                </DropdownMenuContent>
              </DropdownMenu>
            )}
            {commandMenu && <DropdownMenu open={commandsOpen} onOpenChange={setCommandsOpen}>
              <Tooltip>
                <TooltipTrigger asChild>
                  <DropdownMenuTrigger asChild>
                    <InputGroupButton size="icon-sm" aria-label="快捷指令"><SquareSlash /></InputGroupButton>
                  </DropdownMenuTrigger>
                </TooltipTrigger>
                <TooltipContent>快捷指令 <Kbd>/</Kbd></TooltipContent>
              </Tooltip>
              <DropdownMenuContent align="start" collisionPadding={8} className="w-64 max-w-[calc(100dvw-1rem)]"
                onCloseAutoFocus={(e) => {
                  e.preventDefault();
                  const input = inputRef.current;
                  input?.focus();
                  input?.setSelectionRange(input.value.length, input.value.length);
                }}>
                <DropdownMenuGroup>
                  {quickCommands.map((command) => (
                    <DropdownMenuItem key={command.label} disabled={!empty} className="whitespace-normal wrap-anywhere"
                      onSelect={() => onValue(command.prompt)}>
                      <PencilLine />{command.label}
                    </DropdownMenuItem>
                  ))}
                </DropdownMenuGroup>
              </DropdownMenuContent>
            </DropdownMenu>}
          </div>
          <div role="group" aria-label="消息发送动作" className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-1">
            {value.length > 0 && (
              <span aria-label="输入统计" className="px-1 font-mono text-[11px] text-muted-foreground tabular-nums">
                {value.length} 字 · {Math.ceil(value.length / 4)} tokens
              </span>
            )}
            <ContextRing settings={settings} model={model} tokens={contextTokens ?? Math.ceil(value.length / 4)} />
            <span id={statusId} role="status" className={status?.label === "本轮进行中" ? "sr-only" : "min-w-0 empty:hidden"}>
              {status && <WorkbenchStatus tone={status.tone}>{status.label}</WorkbenchStatus>}
            </span>
            {running && <>
              <Tooltip>
                <TooltipTrigger asChild><Button size="sm" variant="ghost" aria-label="停止本轮" aria-disabled={stopping}
                  className={SEND_ACTION_CLASS} ref={onRunningActionRef}
                  onClick={() => { if (!stopping) { stopEpoch.current += 1; onStop(); } }}>
                  {stopping ? <Spinner aria-hidden="true" className="motion-reduce:animate-none" /> : <Square data-icon="inline-start" />}
                  停止
                </Button></TooltipTrigger>
                <TooltipContent>{stopping ? "等待 Studio 确认停止" : "停止本轮"}</TooltipContent>
              </Tooltip>
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button size="sm" variant="outline" aria-label="立即插话" aria-disabled={interruptDisabled}
                    className={SEND_ACTION_CLASS} ref={onRunningActionRef} onClick={() => void submit(true)}>
                    <Zap data-icon="inline-start" />立即插话
                  </Button>
                </TooltipTrigger>
                <TooltipContent>{empty ? "插话需要文字" : "立即插话 · Ctrl+Enter"}</TooltipContent>
              </Tooltip>
            </>}
            <Tooltip>
              <TooltipTrigger asChild>
                <Button size="sm" className={SEND_ACTION_CLASS} aria-label={primaryLabel} aria-describedby={fileBlocker}
                  aria-disabled={actionDisabled} aria-busy={sending || undefined} onClick={() => void submit(false)}>
                  {sending ? <Spinner aria-hidden="true" /> : <ArrowUp data-icon="inline-start" />}
                  {primaryLabel}
                </Button>
              </TooltipTrigger>
              <TooltipContent>{unchecked ? "发送前先检查 XLSX" : undecided ? "先选择成品 SOP 用途" : attachmentsOnly ? primaryLabel : running ? `排队发送 · ${sendHint}` : files.length ? `发送并上传附件 · ${sendHint}` : `发送 · ${sendHint}`}</TooltipContent>
            </Tooltip>
          </div>
        </InputGroupAddon>
      </InputGroup>
      {dragging && (
        <div aria-hidden="true"
          className="pointer-events-none absolute inset-0 z-20 flex flex-col items-center justify-center gap-1 rounded-xl border-2 border-dashed border-border bg-background/95 text-foreground shadow-[var(--shadow-card)]">
          <FileUp className="size-6" />
          <p className="font-medium">松开以加入草稿</p>
          <span className="text-xs">路线 / BOM / STEP / 成品 SOP</span>
        </div>
      )}
    </div>
  );
}
