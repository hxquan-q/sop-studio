import * as A from "@raystack/apsara";
import type { ReactNode, ComponentType } from "react";
import {
  Eye, ShieldAlert, Hourglass, FileUp, ListChecks, ScanSearch, MessageCircleQuestion, CircleMinus, Square,
  PanelRightClose, SquarePen, History, Maximize2, Minimize2, Undo2, CornerDownLeft, Plug, Search,
  CircleCheck, LoaderCircle, Circle, X, ChevronRight, ChevronDown, Wrench, Unplug, FileText, RotateCcw,
  OctagonAlert, OctagonX, GitMerge, CircleQuestionMark, BadgeCheck, CircleDashed, Hammer, ListTodo,
  MessageCircle, Image, FileSpreadsheet, Users,
} from "lucide-react";

type Icon = ComponentType<{ size?: number; strokeWidth?: number; className?: string }>;
const ic = (C: Icon, size = 14, className?: string) => <C size={size} strokeWidth={2} className={className} />;

const STATES = {
  生成中: ["accent", LoaderCircle],
  失败: ["danger", OctagonX],
  冲突: ["danger", GitMerge],
  待确认: ["warning", CircleQuestionMark],
  待审: ["accent", Eye],
  已签: ["success", BadgeCheck],
  草稿: ["neutral", CircleDashed],
} as const;
export type StateName = keyof typeof STATES;
export function StateBadge({ s }: { s: StateName }) {
  const [variant, C] = STATES[s];
  return <A.Badge variant={variant as any} size="small" icon={<C size={12} strokeWidth={2.2} />}>{s}</A.Badge>;
}

export function PanelShell({ title, focus, children }: { title: string; focus?: boolean; children: ReactNode }) {
  return (
    <A.ChatPanel side="right" defaultMode="docked">
      <A.ChatPanel.Header>
        <A.ChatPanel.Title>{title}</A.ChatPanel.Title>
        <A.ChatPanel.Actions>
          {!focus && <A.IconButton size={2} aria-label="对话列表">{ic(History, 15)}</A.IconButton>}
          <A.IconButton size={2} aria-label="新对话">{ic(SquarePen, 15)}</A.IconButton>
          {focus
            ? <A.IconButton size={2} aria-label="还原">{ic(Minimize2, 15)}</A.IconButton>
            : <A.IconButton size={2} aria-label="放大">{ic(Maximize2, 15)}</A.IconButton>}
          <A.IconButton size={2} aria-label="收起">{ic(PanelRightClose, 15)}</A.IconButton>
        </A.ChatPanel.Actions>
      </A.ChatPanel.Header>
      <A.ChatPanel.Content>{children}</A.ChatPanel.Content>
    </A.ChatPanel>
  );
}

export function ChatBody({ children, composer }: { children: ReactNode; composer: ReactNode }) {
  return (
    <A.Chat>
      <A.Chat.Messages aria-label="对话记录">{children}</A.Chat.Messages>
      <A.Chat.Composer>{composer}</A.Chat.Composer>
    </A.Chat>
  );
}

export function UserMsg({ ctx, attach, children }: { ctx?: string; attach?: ReactNode; children: ReactNode }) {
  return (
    <A.Chat.Item>
      <A.Message align="end">
        {ctx && <A.Message.Header><span className="chat-context">{ic(FileText, 12)}{ctx}</span></A.Message.Header>}
        <A.Message.Content>
          {attach}
          <A.Message.Bubble variant="outline">{children}</A.Message.Bubble>
        </A.Message.Content>
      </A.Message>
    </A.Chat.Item>
  );
}

export function AgentMsg({ footer, children }: { footer?: ReactNode; children: ReactNode }) {
  return (
    <A.Chat.Item>
      <A.Message align="start">
        <A.Message.Content>{children}</A.Message.Content>
        {footer && <A.Message.Footer>{footer}</A.Message.Footer>}
      </A.Message>
    </A.Chat.Item>
  );
}

export function Think({ sec, open, steps = [] }: { sec: number; open?: boolean; steps?: [string, string][] }) {
  return (
    <A.Reasoning duration={sec} defaultOpen={open}>
      <A.Reasoning.Trigger>{"思考了 " + sec + " 秒"}</A.Reasoning.Trigger>
      <A.Reasoning.Content>
        {steps.map(([label, body]) => <A.Reasoning.Step key={label} label={label}>{body}</A.Reasoning.Step>)}
      </A.Reasoning.Content>
    </A.Reasoning>
  );
}

export function Prose({ caret, children }: { caret?: boolean; children: ReactNode }) {
  return <A.Message.Bubble variant="ghost">{children}{caret && <span className="chat-caret" aria-hidden="true" />}</A.Message.Bubble>;
}

export function Ref({ children }: { children: ReactNode }) {
  return <span className="chat-ref">{children}</span>;
}

type ToolProps = { icon?: Icon; name: string; arg?: string; meta?: string; state?: "done" | "running" | "blocked"; reason?: string; io?: [string, string]; open?: boolean };
export function Tool({ icon = Wrench, name, arg, meta, state = "done", reason, io, open }: ToolProps) {
  const C = state === "blocked" ? ShieldAlert : state === "running" ? LoaderCircle : icon;
  return (
    <div className="chat-tool" data-state={state}>
      <details open={open}>
        <summary className="chat-tool-row">
          {ic(C, 14, "chat-tool-icon")}
          <span className="chat-tool-name">{name}</span>
          {arg && <code className="chat-tool-arg">{arg}</code>}
          {meta && <span className="chat-tool-meta">{meta}</span>}
          {ic(ChevronRight, 14, "chat-chev")}
        </summary>
        {io && (
          <dl className="chat-tool-body">
            <div><dt>参数</dt><dd><pre>{io[0]}</pre></dd></div>
            <div><dt>返回</dt><dd><pre>{io[1]}</pre></dd></div>
          </dl>
        )}
      </details>
      {reason && <p className="chat-tool-reason">{reason}</p>}
    </div>
  );
}

export function ToolGroup({ title, count, open, children }: { title: string; count: number; open?: boolean; children: ReactNode }) {
  return (
    <details className="chat-tool-group" open={open}>
      <summary className="chat-tool-row">
        {ic(Wrench, 14, "chat-tool-icon")}
        <span className="chat-tool-name">{title}</span>
        <span className="chat-tool-meta">{count + " 个工具"}</span>
        {ic(ChevronRight, 14, "chat-chev")}
      </summary>
      <div className="chat-tool-list">{children}</div>
    </details>
  );
}

type AgentRow = { state: "done" | "running"; name: string; sub: string; body?: ReactNode };
export function Agents({ rows }: { rows: AgentRow[] }) {
  return (
    <div className="chat-agents" role="list" aria-label="子 Agent">
      {rows.map((r) => (
        <div className="chat-agent" data-state={r.state} role="listitem" key={r.name}>
          <details>
            <summary>
              {r.state === "done" ? ic(CircleCheck, 14, "chat-agent-icon") : ic(LoaderCircle, 14, "chat-agent-icon chat-spin")}
              <span className="chat-agent-name">{r.name}</span>
              <span className="chat-agent-sub">{r.sub}</span>
            </summary>
            {r.body && <div className="chat-agent-body">{r.body}</div>}
          </details>
          <div className="chat-agent-action">
            {r.state === "done"
              ? <A.Button size="small" variant="ghost" color="neutral">看差异</A.Button>
              : <A.IconButton size={2} aria-label={"停止" + r.name}>{ic(Square, 13)}</A.IconButton>}
          </div>
        </div>
      ))}
    </div>
  );
}

export function Job({ name, done, total }: { name: string; done: number; total: number }) {
  return (
    <div className="chat-job">
      {ic(Image, 14, "chat-tool-icon")}
      <span className="chat-job-name">{name}</span>
      <span className="chat-bar" role="progressbar" aria-valuenow={done} aria-valuemax={total} aria-label={name}><span style={{ width: Math.round((done / total) * 100) + "%" }} /></span>
      <span className="chat-job-count">{done + "/" + total}</span>
      <A.IconButton size={2} aria-label="取消出图">{ic(X, 14)}</A.IconButton>
    </div>
  );
}

type AskOption = { value: string; source: ReactNode; pressed?: boolean };
export function Ask({ q, options }: { q: string; options: AskOption[] }) {
  return (
    <div className="chat-ask" role="group" aria-label={q}>
      <p className="chat-ask-q">{ic(MessageCircleQuestion, 15)}{q}</p>
      <div className="chat-ask-options">
        {options.map((o) => (
          <button type="button" className="chat-ask-option" aria-pressed={o.pressed ? "true" : "false"} key={o.value}>
            <b>{o.value}</b><span className="chat-source">{o.source}</span>
          </button>
        ))}
        <input className="chat-ask-other" placeholder="其他…" aria-label="其他答案" />
      </div>
      <div className="chat-ask-actions">
        <A.Button size="small">回答</A.Button>
        <A.Button size="small" variant="ghost" color="neutral">先跳过</A.Button>
      </div>
    </div>
  );
}

export type LedgerState = "todo" | "doing" | "verifying" | "done" | "stuck" | "cancelled" | "asking";
const LEDGER: Record<LedgerState, [Icon, string]> = {
  todo: [Circle, "待做"],
  doing: [LoaderCircle, "进行中"],
  verifying: [ScanSearch, "核验中"],
  done: [CircleCheck, "完成"],
  stuck: [OctagonAlert, "卡住"],
  cancelled: [CircleMinus, "取消"],
  asking: [MessageCircleQuestion, "等你回答"],
};
export type LedgerItem = { state: LedgerState; name: string; meta?: string; reason?: string; hover?: boolean };
export function Ledger({ open, items, summaryMeta }: { open?: boolean; items: LedgerItem[]; summaryMeta?: string }) {
  const done = items.filter((i) => i.state === "done").length;
  const total = items.filter((i) => i.state !== "cancelled").length;
  const stuck = items.filter((i) => i.state === "stuck").length;
  const asking = items.filter((i) => i.state === "asking").length;
  return (
    <details className="chat-ledger" open={open}>
      <summary>
        {ic(ListChecks, 14)}
        <span className="chat-ledger-title">{"任务 " + done + "/" + total}</span>
        {summaryMeta && <span className="chat-ledger-sum">{summaryMeta}</span>}
        {stuck > 0 && <span className="chat-ledger-flag" data-tone="danger">{"卡住 " + stuck}</span>}
        {asking > 0 && <span className="chat-ledger-flag" data-tone="warning">{"等你回答 " + asking}</span>}
        {ic(ChevronDown, 14, "chat-chev")}
      </summary>
      <ol>
        {items.map((it) => {
          const [C, label] = LEDGER[it.state];
          const live = it.state === "todo" || it.state === "doing" || it.state === "verifying" || it.state === "asking";
          return (
            <li data-state={it.state} className={it.hover ? "is-hover" : undefined} key={it.name}>
              <span className="chat-ledger-line">
                <span className="chat-ledger-icon" title={label}>{ic(C, 14, it.state === "doing" ? "chat-spin" : undefined)}</span>
                <span className="chat-ledger-name">{it.name}</span>
                {it.meta && <span className="chat-ledger-meta">{it.meta}</span>}
                {live && <A.IconButton size={2} aria-label={"取消 " + it.name} className="chat-ledger-cancel">{ic(X, 13)}</A.IconButton>}
              </span>
              {it.reason && (
                <span className="chat-ledger-reason">
                  <span>{it.reason}</span>
                  <A.Button size="small" variant="outline" color="neutral">去处理</A.Button>
                </span>
              )}
            </li>
          );
        })}
      </ol>
    </details>
  );
}

type ChangeRow = { code: string; name: string; n: number; current?: boolean };
export function Changes({ pages, cells, rows, conflict, confirm }: { pages: number; cells: number; rows: ChangeRow[]; conflict?: { code: string; text: string }; confirm?: string }) {
  return (
    <div className="chat-changes">
      <div className="chat-changes-head">
        <span>{"改了 " + pages + " 页 · " + cells + " 格"}</span>
        <A.Button size="small" variant="ghost" color="neutral" leadingIcon={<Undo2 size={14} strokeWidth={2} />}>撤回本轮</A.Button>
      </div>
      <ul>
        {rows.map((r) => (
          <li key={r.code}>
            <a href={"#/operation/" + r.code} className={r.current ? "is-current" : undefined} aria-current={r.current ? "page" : undefined}>
              <code>{r.code}</code>
              <span className="chat-changes-name">{r.name}</span>
              <span className="chat-changes-n">{r.n + " 格"}</span>
              {ic(ChevronRight, 14, "chat-chev")}
            </a>
          </li>
        ))}
        {conflict && (
          <li className="is-conflict">
            <span className="chat-changes-conflict">
              {ic(GitMerge, 14)}
              <code>{conflict.code}</code>
              <span className="chat-changes-name">{conflict.text}</span>
              <A.Button size="small" variant="outline" color="neutral">看两边</A.Button>
            </span>
          </li>
        )}
      </ul>
      {confirm && (
        <div className="chat-confirm" role="alertdialog" aria-label="撤回本轮">
          <p>{confirm}</p>
          <div className="chat-confirm-actions">
            <A.Button size="small" color="danger">撤回</A.Button>
            <A.Button size="small" variant="ghost" color="neutral">取消</A.Button>
          </div>
        </div>
      )}
    </div>
  );
}

export function Plan({ steps }: { steps: string[] }) {
  return (
    <div className="chat-plan">
      <ol>{steps.map((s) => <li key={s}>{s}</li>)}</ol>
      <div className="chat-plan-actions">
        <A.Button size="small">开始执行</A.Button>
        <A.Button size="small" variant="outline" color="neutral">修改计划</A.Button>
      </div>
    </div>
  );
}

export function Stall({ text }: { text: string }) {
  return (
    <div className="chat-stall" role="status">
      {ic(Hourglass, 15, "chat-stall-icon")}
      <p>{text}</p>
      <div className="chat-stall-actions">
        <A.Button size="small" variant="outline" color="neutral">继续</A.Button>
        <A.Button size="small" variant="ghost" color="neutral">停止</A.Button>
      </div>
    </div>
  );
}

export function ErrorCard({ title, detail }: { title: string; detail: string }) {
  return (
    <div className="chat-error" role="alert">
      {ic(Unplug, 15, "chat-error-icon")}
      <div className="chat-error-text">
        <p>{title}</p>
        <code>{detail}</code>
      </div>
      <div className="chat-error-actions">
        <A.Button size="small" variant="outline" color="neutral" leadingIcon={<RotateCcw size={14} strokeWidth={2} />}>重试</A.Button>
        <A.Button size="small" variant="ghost" color="neutral">去设置</A.Button>
      </div>
    </div>
  );
}

const MODES: Record<string, Icon> = { 派活: Hammer, 计划: ListTodo, 问答: MessageCircle };
type ComposerProps = { mode?: string; model?: string; vision?: boolean; status?: "idle" | "streaming"; value?: string; header?: ReactNode; disabled?: boolean; ledger?: ReactNode; placeholder?: string };
export function Composer({ mode = "派活", model = "qwen3-vl-32b", vision = true, status = "idle", value, header, disabled, ledger, placeholder }: ComposerProps) {
  const ph = placeholder ?? (status === "streaming" ? "排在这一步之后，Ctrl+Enter 立即插话" : "派活，@ 引用工序、零件或页面");
  return (
    <div className="chat-composer-stack">
      {ledger}
      <A.PromptInput defaultValue={value} status={status} disabled={disabled} onSubmit={() => {}}>
        {header && <A.PromptInput.Header>{header}</A.PromptInput.Header>}
        <A.PromptInput.Textarea placeholder={ph} aria-label="消息" />
        <A.PromptInput.Footer>
          <button type="button" className="chat-mode" aria-label={"模式：" + mode} disabled={disabled}>{ic(MODES[mode] ?? Hammer, 13)}{mode}{ic(ChevronDown, 12, "chat-chev")}</button>
          <button type="button" className="chat-model" aria-label={"模型：" + model} disabled={disabled}>{vision && ic(Eye, 13)}{model}{ic(ChevronDown, 12, "chat-chev")}</button>
          <A.PromptInput.Submit aria-label={status === "streaming" ? "停止" : "发送"} />
        </A.PromptInput.Footer>
      </A.PromptInput>
    </div>
  );
}

export function QueueChip({ text }: { text: string }) {
  return (
    <span className="chat-queue">
      {ic(CornerDownLeft, 12)}
      <span className="chat-queue-text">{text}</span>
      <button type="button" aria-label="移出排队">{ic(X, 12)}</button>
    </span>
  );
}

export function FocusChip({ text }: { text: string }) {
  return (
    <span className="chat-focus-chip">
      {ic(FileText, 12)}{text}
      <button type="button" aria-label="去掉焦点">{ic(X, 12)}</button>
    </span>
  );
}

export function Attachment({ name, meta }: { name: string; meta: string }) {
  return (
    <div className="chat-file">
      <span className="chat-file-icon">{ic(FileSpreadsheet, 16)}</span>
      <span className="chat-file-text"><b>{name}</b><span>{meta}</span></span>
    </div>
  );
}

export function Drop() {
  return (
    <div className="chat-drop" aria-hidden="true">
      {ic(FileUp, 24)}
      <p>松开以添加</p>
      <span>路线 / BOM / STEP / 成品 SOP</span>
    </div>
  );
}

export function Empty() {
  return (
    <div className="chat-empty">
      <A.EmptyState icon={<Plug size={20} strokeWidth={2} />} heading="先添加模型服务" primaryAction={<A.Button size="small">去设置</A.Button>} />
    </div>
  );
}

export function Starters({ items }: { items: string[] }) {
  return (
    <div className="chat-starters">
      {items.map((s) => <button type="button" className="chat-starter" key={s}>{s}{ic(ChevronRight, 14, "chat-chev")}</button>)}
    </div>
  );
}

type MentionGroup = { label: string; rows: { code: string; name: string; active?: boolean }[] };
export function MentionMenu({ groups }: { groups: MentionGroup[] }) {
  return (
    <div className="chat-mention" role="listbox" aria-label="引用">
      {groups.map((g) => (
        <div className="chat-mention-group" role="group" aria-label={g.label} key={g.label}>
          <div className="chat-mention-label">{g.label}</div>
          {g.rows.map((r) => (
            <div className={"chat-mention-row" + (r.active ? " is-active" : "")} role="option" aria-selected={r.active ? "true" : "false"} key={r.code}>
              <code>{r.code}</code><span>{r.name}</span>
            </div>
          ))}
        </div>
      ))}
    </div>
  );
}

export type ThreadGroup = { project: string; items: { title: string; when?: string; current?: boolean }[] };
export function Threads({ groups }: { groups: ThreadGroup[] }) {
  return (
    <nav className="chat-threads" aria-label="对话列表">
      <div className="chat-threads-top">
        <A.Button size="small" variant="ghost" color="neutral" leadingIcon={<SquarePen size={14} strokeWidth={2} />} trailingIcon={<A.Kbd>Ctrl N</A.Kbd>}>新对话</A.Button>
        <A.Input size="small" placeholder="搜索对话" leadingIcon={<Search size={12} strokeWidth={2} />} aria-label="搜索对话" />
      </div>
      {groups.map((g) => (
        <section className="chat-threads-group" key={g.project}>
          <h3>{g.project}</h3>
          <ul>
            {g.items.map((t) => (
              <li key={t.title}>
                <a href="#" className={t.current ? "is-current" : undefined} aria-current={t.current ? "page" : undefined}>
                  <span className="chat-threads-title">{t.title}</span>
                  {t.when && <span className="chat-threads-when">{t.when}</span>}
                </a>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </nav>
  );
}

export const Icons = { Users, OctagonAlert };
