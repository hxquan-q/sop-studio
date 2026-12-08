import { Button, IconButton, Menu, PromptInput, Spinner, type PromptInputActions, type PromptInputMessage, type PromptInputStatus } from "@raystack/apsara";
import { ChevronDown, Eye, FileSpreadsheet, FileText, FileUp, Hammer, ListTodo, MessageCircle, Paperclip, X, type LucideIcon } from "lucide-react";
import { useEffect, useRef, useState, type DragEvent, type ReactNode, type RefObject } from "react";
import { createLayoutDraft, recognizeWorkbook, uploadRevision } from "../lib/api";
import { announceWrites, uploadAttachment } from "../lib/chat";
import { formatBytes } from "../lib/labels";
import { navigate } from "../lib/route";
import type { Attachment } from "../model/Attachment";
import type { ChatMode } from "../model/ChatMode";
import type { ChatSettings } from "../model/ChatSettings";
import type { ModelRef } from "../model/ModelRef";
import type { Reference } from "../model/Reference";
import type { UserMessage } from "../model/UserMessage";
import { focusLabel, mentionItems, mentionReferences, modeLabels, type Workspace } from "./labels";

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

/** 能用的模型：已保存密钥的服务下的模型。 */
export function usableModels(settings: ChatSettings | undefined) {
  return (settings?.providers ?? []).filter((p) => p.keySet && p.models.length > 0);
}

export function Composer({
  ws, focus, settings, mode, model, onMode, onModel, running, disabled, value, onValue, actionsRef, pickRef, ledger, alert,
  ensureConversation, onSend, onStop, run,
}: {
  ws?: Workspace;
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
  onValue: (markup: string) => void;
  actionsRef: RefObject<PromptInputActions | null>;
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
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [uploading, setUploading] = useState(0);
  const [sending, setSending] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [dismissed, setDismissed] = useState("");
  const [workbooks, setWorkbooks] = useState<File[]>([]);
  const [recognizing, setRecognizing] = useState(0);
  const [acting, setActing] = useState(false);
  const interrupt = useRef(false);
  const dragDepth = useRef(0);
  const fileInput = useRef<HTMLInputElement>(null);
  const mounted = useRef(true);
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
  const status: PromptInputStatus = sending ? "submitted" : running && empty ? "streaming" : "idle";
  const placeholder = disabled ? "添加模型服务后就能派活" : running ? "排在这一步之后，Ctrl+Enter 立即插话" : PLACEHOLDERS[mode];
  const ModeIcon = MODES.find((m) => m.mode === mode)?.icon ?? Hammer;

  async function submit(message: PromptInputMessage) {
    const now = interrupt.current;
    interrupt.current = false;
    setSending(true);
    const sent = await onSend({
      text: message.text,
      mentions: mentionReferences(message.mentions),
      focus: focusOn,
      attachments,
    }, now);
    // 换了对话这个输入框就卸下了，不能去清新对话的输入。
    if (!mounted.current) return;
    setSending(false);
    if (sent) {
      onValue("");
      setAttachments([]);
    }
  }

  async function upload(files: File[]) {
    if (!files.length || disabled) return;
    setUploading((n) => n + files.length);
    await run(async () => {
      const cid = await ensureConversation();
      for (const file of files) {
        const attachment = await uploadAttachment(cid, file);
        setAttachments((list) => [...list, attachment]);
        setUploading((n) => n - 1);
      }
    });
    setUploading(0);
  }

  /** 成品 SOP 不直接作为附件，先在横幅里选要做什么；识别不出的工作簿和其他文件照旧上传。 */
  async function receive(files: File[]) {
    const books = files.filter((file) => WORKBOOK.test(file.name));
    const others = files.filter((file) => !WORKBOOK.test(file.name));
    if (!books.length) return upload(others);
    setRecognizing((n) => n + books.length);
    const plain: File[] = [];
    const recognized = await run(async () => {
      for (const file of books) {
        const { sheets } = await recognizeWorkbook(file);
        if (sheets.some((sheet) => sheet.sop)) setWorkbooks((list) => [...list, file]);
        else plain.push(file);
      }
    });
    setRecognizing((n) => n - books.length);
    if (recognized) await upload([...others, ...plain]);
  }

  const dismiss = (file: File) => setWorkbooks((list) => list.filter((item) => item !== file));

  async function act(file: File, action: () => Promise<void>) {
    setActing(true);
    const done = await run(action);
    setActing(false);
    if (done) dismiss(file);
  }

  const projectId = ws?.projectId;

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
    <div className="chat-composer-stack" {...dragHandlers}>
      {ledger}
      {alert}
      {workbooks.map((file, index) => (
        <div className="chat-banner" role="status" key={`${index}:${file.name}`}>
          <FileSpreadsheet size={14} strokeWidth={2} />
          <span>{file.name}</span>
          <Button size="small" variant="outline" color="neutral" disabled={acting} onClick={() => void act(file, async () => {
            const draft = await createLayoutDraft(file);
            navigate({ page: "layout", draftId: draft.id });
          })}>抽取版式</Button>
          {projectId !== undefined && (
            <Button size="small" variant="outline" color="neutral" disabled={acting} onClick={() => void act(file, async () => {
              const revision = await uploadRevision(projectId, file);
              announceWrites([]);
              navigate({ page: "review", revision: revision.number });
            })}>回传复审</Button>
          )}
          <Button size="small" variant="outline" color="neutral" disabled={acting || disabled} onClick={() => {
            dismiss(file);
            void upload([file]);
          }}>作为附件</Button>
          <IconButton size={1} aria-label={`关闭 ${file.name}`} onClick={() => dismiss(file)}>
            <X size={12} strokeWidth={2} />
          </IconButton>
        </div>
      ))}
      <div onKeyDownCapture={(e) => {
        if (e.key === "Enter") interrupt.current = running && (e.ctrlKey || e.metaKey);
        else if (e.key === "Escape" && running && !menuOpen) onStop();
      }}>
        <PromptInput value={value} onValueChange={(markup) => onValue(markup)} status={status} disabled={disabled}
          actionsRef={actionsRef} onSubmit={(message) => void submit(message)} onStop={onStop}>
          {header && (
            <PromptInput.Header>
              {focusOn && (
                <span className="chat-focus-chip">
                  <FileText size={12} strokeWidth={2} />{focusLabel(ws, focusOn)}
                  <button type="button" aria-label="去掉焦点" onClick={() => setDismissed(focusKey)}><X size={12} strokeWidth={2} /></button>
                </span>
              )}
              {attachments.map((file) => (
                <span className="chat-file" key={file.id}>
                  <span className="chat-file-icon"><FileSpreadsheet size={16} strokeWidth={2} /></span>
                  <span className="chat-file-text"><b>{file.name}</b><span>{formatBytes(file.bytes)}</span></span>
                  <button type="button" className="chat-file-remove" aria-label={`移除 ${file.name}`}
                    onClick={() => setAttachments((list) => list.filter((f) => f.id !== file.id))}>
                    <X size={12} strokeWidth={2} />
                  </button>
                </span>
              ))}
              {uploading > 0 && (
                <span className="chat-file" data-state="uploading">
                  <span className="chat-file-icon"><Spinner size={2} aria-hidden="true" /></span>
                  <span className="chat-file-text"><b>{`正在上传 ${uploading} 个文件`}</b></span>
                </span>
              )}
              {recognizing > 0 && (
                <span className="chat-file" data-state="uploading">
                  <span className="chat-file-icon"><Spinner size={2} aria-hidden="true" /></span>
                  <span className="chat-file-text"><b>{`正在识别 ${recognizing} 个工作簿`}</b></span>
                </span>
              )}
            </PromptInput.Header>
          )}
          <PromptInput.Editor placeholder={placeholder} aria-label="消息" />
          <PromptInput.Mentions trigger="@" items={mentionItems(ws)} emptyMessage="没有匹配的工序、零件或页面"
            onOpenChange={setMenuOpen} />
          <PromptInput.Footer>
            <button type="button" className="chat-attach" aria-label="添加文件" disabled={disabled}
              onClick={() => fileInput.current?.click()}>
              <Paperclip size={14} strokeWidth={2} />
            </button>
            <input ref={fileInput} type="file" multiple hidden aria-label="添加文件" onChange={(e) => {
              const files = [...(e.currentTarget.files ?? [])];
              e.currentTarget.value = "";
              void receive(files);
            }} />
            <Menu>
              <Menu.Trigger className="chat-mode" aria-label={`模式：${modeLabels[mode]}`} disabled={disabled}>
                <ModeIcon size={13} strokeWidth={2} />{modeLabels[mode]}<ChevronDown size={12} strokeWidth={2} className="chat-chev" />
              </Menu.Trigger>
              <Menu.Content align="start">
                {MODES.map(({ mode: m, icon: C }) => (
                  <Menu.Item key={m} leadingIcon={<C size={14} strokeWidth={2} />} onClick={() => onMode(m)}>{modeLabels[m]}</Menu.Item>
                ))}
              </Menu.Content>
            </Menu>
            <Menu>
              <Menu.Trigger className="chat-model" aria-label={`模型：${model?.model ?? "未选择"}`} disabled={disabled}>
                {spec?.vision && <Eye size={13} strokeWidth={2} aria-label="能读图" />}
                {model?.model ?? "未配置模型"}
                <ChevronDown size={12} strokeWidth={2} className="chat-chev" />
              </Menu.Trigger>
              <Menu.Content align="start">
                {providers.map((provider) => (
                  <Menu.Group key={provider.id}>
                    <Menu.Label>{provider.name}</Menu.Label>
                    {provider.models.map((m) => (
                      <Menu.Item key={m.id} trailingIcon={m.vision ? <Eye size={13} strokeWidth={2} aria-label="能读图" /> : undefined}
                        onClick={() => onModel({ providerId: provider.id, model: m.id })}>
                        {m.id}
                      </Menu.Item>
                    ))}
                  </Menu.Group>
                ))}
              </Menu.Content>
            </Menu>
            <PromptInput.Submit aria-label={status === "idle" ? "发送" : "停止"} />
          </PromptInput.Footer>
        </PromptInput>
      </div>
      {dragging && (
        <div className="chat-drop" aria-hidden="true">
          <FileUp size={24} strokeWidth={2} />
          <p>松开以添加</p>
          <span>路线 / BOM / STEP / 成品 SOP</span>
        </div>
      )}
    </div>
  );
}
