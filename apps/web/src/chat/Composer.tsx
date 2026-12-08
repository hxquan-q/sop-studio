import { Menu, PromptInput, Spinner, type PromptInputActions, type PromptInputMessage, type PromptInputStatus } from "@raystack/apsara";
import { ChevronDown, Eye, FileSpreadsheet, FileText, FileUp, Hammer, ListTodo, MessageCircle, Paperclip, X, type LucideIcon } from "lucide-react";
import { useEffect, useRef, useState, type DragEvent, type ReactNode, type RefObject } from "react";
import { uploadAttachment } from "../lib/chat";
import { formatBytes } from "../lib/labels";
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

/** 能用的模型：已保存密钥的服务下的模型。 */
export function usableModels(settings: ChatSettings | undefined) {
  return (settings?.providers ?? []).filter((p) => p.keySet && p.models.length > 0);
}

export function Composer({
  ws, focus, settings, mode, model, onMode, onModel, running, disabled, value, onValue, actionsRef, ledger, alert,
  ensureConversation, onSend, onStop, run, onTemplateFile,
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
  ledger?: ReactNode;
  alert?: ReactNode;
  ensureConversation: () => Promise<string>;
  /** 交一条消息，成功后清空输入框。 */
  onSend: (message: UserMessage, interrupt: boolean) => Promise<boolean>;
  onStop: () => void;
  run: (action: () => Promise<unknown>) => Promise<boolean>;
  /** 工程师选择把拖入的成品 SOP 用于母版抽取。 */
  onTemplateFile?: (file: File) => void;
}) {
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [uploading, setUploading] = useState(0);
  const [sending, setSending] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [dismissed, setDismissed] = useState("");
  const [pendingWorkbooks, setPendingWorkbooks] = useState<File[]>([]);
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

  function receive(files: File[]) {
    const only = files[0];
    if (files.length === 1 && only && onTemplateFile && only.name.toLowerCase().endsWith(".xlsx")) {
      setPendingWorkbooks((list) => [...list, only]);
      return;
    }
    void upload(files);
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
      receive([...e.dataTransfer.files]);
    },
  };

  const header = focusOn || attachments.length > 0 || uploading > 0;
  const pendingWorkbook = pendingWorkbooks[0];

  return (
    <div className="chat-composer-stack" {...dragHandlers}>
      {pendingWorkbook && (
        <div className="chat-workbook-choice">
          <FileSpreadsheet size={15} strokeWidth={2} />
          <span>{pendingWorkbook.name}</span>
          <button type="button" onClick={() => {
            const file = pendingWorkbook;
            setPendingWorkbooks((list) => list.slice(1));
            onTemplateFile?.(file);
          }}>抽取母版</button>
          <button type="button" disabled={disabled} onClick={() => {
            const file = pendingWorkbook;
            setPendingWorkbooks((list) => list.slice(1));
            void upload([file]);
          }}>作为附件</button>
          <button type="button" aria-label="取消" onClick={() => setPendingWorkbooks((list) => list.slice(1))}><X size={12} strokeWidth={2} /></button>
        </div>
      )}
      {ledger}
      {alert}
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
              receive(files);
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
