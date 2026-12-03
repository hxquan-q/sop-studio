/* 生成 Agent 对话样稿：在工序编审页（operation.html）上叠加对话面板，输出 5 个静态 HTML。 */
import { renderToStaticMarkup } from "react-dom/server";
import * as A from "@raystack/apsara";
import type { ReactElement, ReactNode, ComponentType } from "react";
import {
  MessagesSquare, Settings, Info, PenLine, Undo2, CircleCheck, OctagonAlert, Plug, Users, Keyboard,
  GitCompare, FileSearch, FileText, Plus, ClipboardCheck, FilePen, Scale,
} from "lucide-react";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import * as P from "./parts";

type Icon = ComponentType<{ size?: number; strokeWidth?: number; className?: string }>;

const here = path.dirname(fileURLToPath(import.meta.url));
const out = path.resolve(here, "..");
const web = path.resolve(here, "../../../../apps/web");
const fromWeb = createRequire(path.join(web, "package.json"));
const { JSDOM } = fromWeb("jsdom");
const postcss = createRequire(fromWeb.resolve("vite"))("postcss");

const opHtml = fs.readFileSync(path.join(here, "operation.html"), "utf8");
const chatCss = fs.readFileSync(path.join(here, "chat.css"), "utf8");
const allCss = postcss.parse(
  fs.readFileSync(fromWeb.resolve("@raystack/apsara/style-no-fonts.css"), "utf8") + "\n" +
  fs.readFileSync(path.join(web, "src/styles.css"), "utf8"),
);

/* ---------- DOM 工具 ---------- */

function R(el: ReactElement) {
  let h = renderToStaticMarkup(el);
  h = h.replace(/<style[^>]*>(?:(?!<\/style>)[\s\S])*?base-ui(?:(?!<\/style>)[\s\S])*?<\/style>/g, "");
  h = h.replace(/\sdata-mode-starting(="[^"]*")?/g, "");
  if (h.includes("<style")) throw new Error("组件输出了未处理的 <style>：" + h.slice(h.indexOf("<style"), h.indexOf("<style") + 160));
  return h;
}

function frag(d: Document, html: string) {
  const t = d.createElement("template");
  t.innerHTML = html;
  return t.content;
}

function $(d: Document | Element, sel: string) {
  const e = d.querySelector(sel);
  if (!e) throw new Error("找不到 " + sel);
  return e as HTMLElement;
}

function base(title: string) {
  const dom = new JSDOM(
    '<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>' +
      title + '</title></head><body><div id="root">' + opHtml + "</div></body></html>",
  );
  const d: Document = dom.window.document;
  const main = $(d, ".sop-main");
  const body = d.createElement("div");
  body.className = "sop-body";
  main.replaceWith(body);
  body.append(main);
  $(d, ".sop-actions").append(frag(d, R(
    <>
      <span className="sop-actions-sep" aria-hidden="true" />
      <A.Button variant="ghost" color="neutral" className="sop-chat-toggle" aria-pressed="true"
        leadingIcon={<MessagesSquare size={15} strokeWidth={2} />} trailingIcon={<A.Kbd>Ctrl L</A.Kbd>}>对话</A.Button>
      <A.IconButton size={4} className="sop-icon-btn" aria-label="设置"><Settings size={16} strokeWidth={2} /></A.IconButton>
    </>,
  )));
  // operation.html 截自已改好的页面；样稿从复审未过的状态出发。
  $(d, ".pick.is-flagged:not(.sheet-pair)").textContent = "28";
  $(d, ".pick.sheet-pair.is-flagged b").textContent = "—";
  return d;
}

type RailItem = { icon: Icon; label: string; count?: number; tone?: "accent" | "danger" };
function setRail(d: Document, items: RailItem[]) {
  $(d, ".op-side").after(frag(d, R(
    <div className="op-rail" role="toolbar" aria-orientation="vertical" aria-label="检查器">
      {items.map(({ icon: I, label, count, tone }) => (
        <span className="op-rail-item" key={label}>
          <A.IconButton size={3} aria-label={label}><I size={16} strokeWidth={2} /></A.IconButton>
          {count != null && <span className="op-rail-count" data-tone={tone === "accent" ? "accent" : undefined}>{count}</span>}
        </span>
      ))}
    </div>,
  )));
}

function setItem(d: Document, code: string, s: P.StateName, dot?: boolean) {
  const item = [...d.querySelectorAll(".op-item")].find((a) => a.querySelector("code")?.textContent === code);
  if (!item) throw new Error("找不到工序 " + code);
  const line = $(item, ".op-item-line");
  const html = (dot ? R(<span className="op-agent-dot" role="img" aria-label="Agent 改过" />) : "") + R(<P.StateBadge s={s} />);
  const old = line.querySelector("[data-slot=badge]");
  if (old) old.replaceWith(frag(d, html));
  else line.append(frag(d, html));
}

function setToolbar(d: Document, s: P.StateName, summary: string) {
  $(d, ".op-toolbar [data-slot=badge]").replaceWith(frag(d, R(<P.StateBadge s={s} />)));
  $(d, ".op-toolbar .op-summary").textContent = summary;
}

function markAgentCells(d: Document, diff?: boolean) {
  const qty = $(d, ".pick.is-flagged:not(.sheet-pair)");
  const pair = $(d, ".pick.sheet-pair.is-flagged");
  if (diff) {
    qty.innerHTML = "<s>28</s><ins>4</ins>";
    $(pair, "b").innerHTML = "<s>—</s><ins>16.5±0.5 kgf.cm</ins>";
  } else {
    qty.textContent = "4";
    $(pair, "b").textContent = "16.5±0.5 kgf.cm";
  }
  for (const p of [qty, pair]) {
    p.classList.remove("is-flagged");
    p.classList.add("is-agent-changed");
    p.closest("tr")?.classList.remove("is-row-flagged");
  }
}

/* 页面一侧的联动：Agent 第 7 轮写入了 A05 两格 */
function agentWrote(d: Document) {
  setItem(d, "A05", "草稿", true);
  setItem(d, "A07-1", "生成中", true);
  setToolbar(d, "草稿", "第 7 轮 Agent 写入 2 格");
}

function ChangeSection() {
  return (
    <section className="sop-section">
      <header className="sop-section-head"><h3>本页改动<span className="sop-count">2</span></h3></header>
      <ul className="sop-findings">
        <li className="sop-finding is-change">
          <button type="button" className="sop-finding-main">
            <span className="sop-finding-target"><code>A05</code>物料 KD900000000006 · 本工序用量</span>
            <span className="sop-finding-message">按 BOM 改回本工序用量</span>
            <span className="sop-finding-values"><span>原 <b>28</b></span><span>改为 <b>4</b></span></span>
            <span className="sop-finding-by">Agent · 第 7 轮</span>
          </button>
          <ul className="sop-sources">
            <li><span className="sop-source-kind">BOM</span><code>第 14 行</code></li>
            <li><span className="sop-source-kind">受控 SOP</span><code>A05!AD4</code></li>
          </ul>
        </li>
        <li className="sop-finding is-change">
          <button type="button" className="sop-finding-main">
            <span className="sop-finding-target"><code>A05</code>参数 · 螺钉M3系列</span>
            <span className="sop-finding-message">补回被删的工艺参数</span>
            <span className="sop-finding-values"><span>原 <b>—</b></span><span>改为 <b>16.5±0.5 kgf.cm</b></span></span>
            <span className="sop-finding-by">Agent · 第 7 轮</span>
          </button>
          <ul className="sop-sources">
            <li><span className="sop-source-kind">受控 SOP</span><code>A05!M38</code></li>
          </ul>
        </li>
      </ul>
    </section>
  );
}

/* ---------- 样式裁剪与输出 ---------- */

const DYNAMIC = /::?(?:hover|focus-visible|focus-within|focus|active|checked|disabled|enabled|indeterminate|placeholder-shown|placeholder|before|after|marker|selection|visited|link|target|invalid|valid|read-only|read-write|required|optional|first-letter|first-line|backdrop|file-selector-button|-webkit-[\w-]+|-moz-[\w-]+)(?:\([^)]*\))?/g;

function prune(d: Document) {
  const root = allCss.clone();
  root.walkComments((c: any) => c.remove());
  root.walkAtRules("import", (a: any) => a.remove());
  root.walkRules((rule: any) => {
    if (rule.parent?.type === "atrule" && /keyframes$/.test(rule.parent.name)) return;
    const keep = rule.selectors.filter((s: string) => {
      const t = s.replace(DYNAMIC, "").trim();
      if (!t || /^[>+~]|[>+~]$/.test(t)) return true;
      try { return d.querySelector(t) != null; } catch { return true; }
    });
    if (keep.length) rule.selectors = keep;
    else rule.remove();
  });
  root.walkDecls((decl: any) => {
    if (/\d(?:d|s|l)?vh\b/.test(decl.value)) return decl.remove();
    // 色板分量保留 3 位小数：肉眼无差，也避免 4 位小数碰上机型扫描的数字。
    decl.value = decl.value.replace(/oklch\([^)]*\)/g, (c: string) => c.replace(/\d+\.\d{4,}/g, (n) => String(+(+n).toFixed(3))));
  });
  for (let changed = true; changed;) {
    changed = false;
    root.walk((n: any) => {
      if ((n.type === "rule" || n.type === "atrule") && n.nodes && n.nodes.length === 0) { n.remove(); changed = true; }
    });
  }
  return root.toString() + "\n" + chatCss;
}

const ON_LOAD = [
  "addEventListener('load', function () {",
  "  document.querySelectorAll('[data-slot=chat-messages]').forEach(function (m) {",
  "    [m].concat(Array.from(m.querySelectorAll('*'))).forEach(function (e) {",
  "      var oy = getComputedStyle(e).overflowY;",
  "      if ((oy === 'auto' || oy === 'scroll') && e.scrollHeight > e.clientHeight) e.scrollTop = e.scrollHeight;",
  "    });",
  "  });",
  "  document.querySelectorAll('.op-list').forEach(function (l) {",
  "    var a = l.querySelector('.is-active');",
  "    if (!a) return;",
  "    var lr = l.getBoundingClientRect(), ar = a.getBoundingClientRect();",
  "    l.scrollTop += ar.top - lr.top - (lr.height - ar.height) / 2;",
  "  });",
  "});",
].join("\n");

function write(name: string, d: Document) {
  const style = d.createElement("style");
  style.textContent = prune(d);
  d.head.append(style);
  const script = d.createElement("script");
  script.textContent = ON_LOAD;
  d.body.append(script);
  const html = "<!doctype html>\n" + d.documentElement.outerHTML + "\n";
  fs.writeFileSync(path.join(out, name + ".html"), html.replace(/\r?\n/g, "\r\n"));
  console.log("wrote " + name + ".html " + Math.round(html.length / 1024) + " KB");
}

/* ---------- 共用对话片段 ---------- */

const ASSIGN = <P.UserMsg ctx="工序编审 · A05">复审没过的工序都修一下，A06 出图好了接着生成修订。拿不准的问我。</P.UserMsg>;

const READ_GROUP = (open?: boolean) => (
  <P.ToolGroup title="读取了复审结论和 3 个页面" count={4} open={open}>
    <P.Tool icon={ClipboardCheck} name="读取复审结论" arg="r11" meta="3 道未过" />
    <P.Tool icon={FileSearch} name="读取页面" arg="A05" />
    <P.Tool icon={FileSearch} name="读取页面" arg="A07-1" />
    <P.Tool icon={FileSearch} name="读取页面" arg="P07" />
  </P.ToolGroup>
);

/* ---------- 1. 运行中：派活后 Agent 在干活 ---------- */

function working() {
  const d = base("SOP Studio · 对话 · 运行中");
  agentWrote(d);
  $(d, ".op-toolbar").append(frag(d, R(
    <div className="op-toolbar-actions">
      <A.Button variant="ghost" color="neutral" size="small" leadingIcon={<GitCompare size={14} strokeWidth={2} />}>看差异</A.Button>
      <A.Button variant="outline" color="neutral" size="small" disabled title="有草稿，确认后才能署名"
        leadingIcon={<PenLine size={14} strokeWidth={2} />}>署名</A.Button>
    </div>,
  )));
  markAgentCells(d);
  for (const b of d.querySelectorAll(".sop-findings [data-slot=badge]")) {
    b.replaceWith(frag(d, R(<A.Badge variant="accent" size="micro">待复审</A.Badge>)));
  }
  $(d, ".inspector").prepend(frag(d, R(<ChangeSection />)));
  setRail(d, [
    { icon: GitCompare, label: "本页改动", count: 2, tone: "accent" },
    { icon: OctagonAlert, label: "本页发现", count: 2, tone: "danger" },
    { icon: Info, label: "页面" },
  ]);

  const ledger = (
    <P.Ledger open items={[
      { state: "done", name: "读取复审 r11" },
      { state: "verifying", name: "返工 A05", meta: "核验中 1/3" },
      { state: "doing", name: "重出 A07-1 配图", meta: "2/3" },
      { state: "asking", name: "确认 P07 清洗时间", meta: "等你回答" },
      { state: "doing", name: "等 A06 出图", meta: "12/31" },
      { state: "todo", name: "生成 r12" },
      { state: "todo", name: "复审 r12" },
    ]} />
  );
  $(d, ".sop-body").append(frag(d, R(
    <P.PanelShell title="DEMO-F01 复审返工">
      <P.ChatBody composer={<P.Composer status="streaming" ledger={ledger} />}>
        {ASSIGN}
        <P.AgentMsg>
          <P.Think sec={8} />
          <P.Prose>
            r11 有 3 道工序没过：<P.Ref>A05</P.Ref> 两条阻断，<P.Ref>A07-1</P.Ref> 出图失败，<P.Ref>P07</P.Ref> 待确认。
            <P.Ref>A05</P.Ref> 和 <P.Ref>A07-1</P.Ref> 分给两个子 Agent 并行返工，<P.Ref>P07</P.Ref> 需要你来定。
          </P.Prose>
          {READ_GROUP()}
          <P.Agents rows={[
            { state: "done", name: "返工 A05", sub: "改了 1 页 · 2 格" },
            { state: "running", name: "重出 A07-1 配图", sub: "第 2/3 轮" },
          ]} />
          <P.Tool state="blocked" icon={CircleCheck} name="标记任务完成" arg="返工 A05"
            reason="修订 r12 还没有复审结论，生成并复审后才能标记完成。" />
          <P.Job name="A06 出图" done={12} total={31} />
          <P.Ask q="P07 超声清洗时间两边不一致，用哪个？" options={[
            { value: "5 min", source: <>受控 SOP · <code>P07!K12</code></> },
            { value: "3 min", source: "公司库 · 清洗-超声 v3" },
          ]} />
          <P.Prose caret>等你定 <P.Ref>P07</P.Ref> 的同时，我先核对 <P.Ref>A06</P.Ref> 已出的 12 张图</P.Prose>
        </P.AgentMsg>
      </P.ChatBody>
    </P.PanelShell>,
  )));
  write("working", d);
}

/* ---------- 2. 专注：放大成整页，左侧对话列表 ---------- */

function focus() {
  const d = base("SOP Studio · 对话 · 专注");
  $(d, ".sop-body").classList.add("is-focus");
  const ledger = (
    <P.Ledger open items={[
      { state: "done", name: "返工 A02–A04" },
      { state: "stuck", name: "修 A09 扭矩", meta: "返工 3/3", reason: "受控 SOP 与公司库扭矩不一致，复审仍不通过" },
      { state: "cancelled", name: "重出 P03 配图" },
      { state: "todo", name: "解析工作表结构", hover: true },
      { state: "todo", name: "起草版式 TPL-A3-02" },
      { state: "todo", name: "抽出公司库候选" },
      { state: "todo", name: "试渲染 3 页" },
      { state: "todo", name: "交给你确认" },
    ]} />
  );
  $(d, ".sop-body").append(frag(d, R(
    <P.PanelShell title="A 段复审与公司模板" focus>
      <div className="chat-focus">
        <P.Threads groups={[
          { project: "示例滤波器（镀银）", items: [
            { title: "A 段复审与公司模板", current: true },
            { title: "DEMO-F01 复审返工", when: "12 分钟前" },
            { title: "补齐封面和目录", when: "昨天" },
          ] },
          { project: "配图联验项目", items: [{ title: "出图失败排查", when: "3 天前" }] },
          { project: "未归项目", items: [{ title: "模型连接测试", when: "11月28日" }] },
        ]} />
        <P.ChatBody composer={<P.Composer mode="计划" model="deepseek-v3.2" vision={false} ledger={ledger} />}>
          <P.UserMsg>按复审意见把 A 段工序都过一遍</P.UserMsg>
          <P.AgentMsg footer="deepseek-v3.2 · 2 分 40 秒 · 改了 3 页">
            <P.Think sec={14} />
            <P.Prose>
              <P.Ref>A02</P.Ref>–<P.Ref>A04</P.Ref> 按复审意见改完了，<P.Ref>A08</P.Ref> 你在这期间改过，我没有覆盖。
            </P.Prose>
            <P.ToolGroup title="读取、改写并生成修订" count={9}>
              <P.Tool icon={ClipboardCheck} name="读取复审结论" arg="r9" />
              <P.Tool icon={FileSearch} name="读取页面" arg="A02" />
              <P.Tool icon={FileSearch} name="读取页面" arg="A03" />
              <P.Tool icon={FileSearch} name="读取页面" arg="A04" />
              <P.Tool icon={FileSearch} name="读取页面" arg="A08" />
              <P.Tool icon={FilePen} name="写入页面" arg="A02" meta="6 格" />
              <P.Tool icon={FilePen} name="写入页面" arg="A03" meta="9 格" />
              <P.Tool icon={FilePen} name="写入页面" arg="A04" meta="2 格" />
              <P.Tool icon={FileText} name="生成修订" arg="r10" />
            </P.ToolGroup>
            <P.Changes pages={3} cells={17}
              rows={[
                { code: "A02", name: "装配端口连接器", n: 6 },
                { code: "A03", name: "装配交叉耦合", n: 9 },
                { code: "A04", name: "装配低通、连接杆组件及TX端口谐振柱", n: 2 },
              ]}
              conflict={{ code: "A08", text: "你在这期间改过，未覆盖" }}
              confirm="撤回第 6 轮的 17 格改动？修订 r10 保留为历史。" />
          </P.AgentMsg>
          <P.UserMsg attach={<P.Attachment name="示例成品SOP-DEMO-F02.xlsx" meta="成品 SOP · 31 个工作表 · 2.4 MB" />}>做成公司模板</P.UserMsg>
          <P.AgentMsg>
            <P.Think sec={6} />
            <P.Prose>先看了结构：31 个工作表，A3 横版，和 TPL-A3-01 的表头区一致、物料区多两列。按下面的步骤做，确认后开始。</P.Prose>
            <P.Plan steps={[
              "解析 31 个工作表的结构",
              "识别版式区域，起草版式 TPL-A3-02",
              "抽出可复用工序作为公司库候选，拿不准的问你",
              "用 DEMO-F01 试渲染 3 页",
              "交给你确认，由你写入公司库",
            ]} />
          </P.AgentMsg>
        </P.ChatBody>
      </div>
    </P.PanelShell>,
  )));
  write("focus", d);
}

/* ---------- 3. 完成后看差异：编审页对比视图 ---------- */

function diff() {
  const d = base("SOP Studio · 对话 · 看差异");
  setItem(d, "A05", "草稿", true);
  setItem(d, "A07-1", "草稿", true);
  setItem(d, "P07", "草稿", true);
  setToolbar(d, "草稿", "第 7 轮 Agent 写入 2 格");
  $(d, ".op-toolbar").append(frag(d, R(
    <div className="op-toolbar-actions">
      <A.Tabs variant="segmented" size="small" defaultValue="diff" className="op-view">
        <A.Tabs.List>
          <A.Tabs.Tab value="after">改后</A.Tabs.Tab>
          <A.Tabs.Tab value="diff">对比</A.Tabs.Tab>
        </A.Tabs.List>
      </A.Tabs>
      <A.Button variant="outline" color="neutral" size="small" leadingIcon={<Undo2 size={14} strokeWidth={2} />}>撤回本页</A.Button>
      <A.Button variant="solid" size="small" leadingIcon={<CircleCheck size={14} strokeWidth={2} />}>确认草稿</A.Button>
    </div>,
  )));
  markAgentCells(d, true);
  const sections = d.querySelectorAll(".inspector > section");
  sections[0].replaceWith(frag(d, R(<ChangeSection />)));
  $(d, ".sop-fields").append(frag(d, '<div class="is-emphasis"><dt>Agent 写入</dt><dd>2 · 第 7 轮</dd></div>'));
  setRail(d, [
    { icon: GitCompare, label: "本页改动", count: 2, tone: "accent" },
    { icon: Info, label: "页面" },
  ]);

  const ledger = (
    <P.Ledger items={[
      { state: "done", name: "读取复审 r11" },
      { state: "done", name: "返工 A05" },
      { state: "done", name: "重出 A07-1 配图" },
      { state: "done", name: "确认 P07 清洗时间" },
      { state: "done", name: "等 A06 出图" },
      { state: "done", name: "生成 r12" },
      { state: "done", name: "复审 r12" },
    ]} />
  );
  $(d, ".sop-body").append(frag(d, R(
    <P.PanelShell title="DEMO-F01 复审返工">
      <P.ChatBody composer={<P.Composer ledger={ledger} />}>
        {ASSIGN}
        <P.AgentMsg>
          <P.Think sec={8} />
          <P.Prose>r11 有 3 道工序没过，<P.Ref>A05</P.Ref> 和 <P.Ref>A07-1</P.Ref> 分给子 Agent 返工，<P.Ref>P07</P.Ref> 需要你来定。</P.Prose>
          {READ_GROUP()}
        </P.AgentMsg>
        <P.UserMsg>5 min，按受控 SOP</P.UserMsg>
        <P.AgentMsg footer="qwen3-vl-32b · 6 分 12 秒 · 改了 3 页">
          <P.ToolGroup title="生成并复审修订 r12" count={5}>
            <P.Tool icon={FilePen} name="写入页面" arg="P07" meta="1 格" />
            <P.Tool icon={FileSearch} name="等待 A06 出图" meta="31/31" />
            <P.Tool icon={FileText} name="生成修订" arg="r12" />
            <P.Tool icon={Scale} name="复审修订" arg="r12" meta="通过" />
            <P.Tool icon={CircleCheck} name="标记任务完成" meta="7 项" />
          </P.ToolGroup>
          <P.Prose>
            r12 复审通过：<P.Ref>A05</P.Ref>、<P.Ref>A07-1</P.Ref> 已修，<P.Ref>P07</P.Ref> 按受控 SOP 改为 5 min。三页都是草稿，确认后可以署名。
          </P.Prose>
          <P.Changes pages={3} cells={6} rows={[
            { code: "A05", name: "装配端口谐振柱", n: 2, current: true },
            { code: "A07-1", name: "装配非端口谐振柱", n: 3 },
            { code: "P07", name: "谐振柱预处理", n: 1 },
          ]} />
        </P.AgentMsg>
      </P.ChatBody>
    </P.PanelShell>,
  )));
  write("diff", d);
}

/* ---------- 4. 设置：模型服务 / 子 Agent / 快捷键 ---------- */

function settings() {
  const d = base("SOP Studio · 设置");
  $(d, ".sop-main").remove();
  $(d, ".sop-chat-toggle").setAttribute("aria-pressed", "false");
  $(d, ".sop-icon-btn").classList.add("sop-icon-pressed");
  $(d, ".sop-nav").classList.add("is-idle");
  for (const t of d.querySelectorAll(".sop-nav [role=tab]")) {
    t.setAttribute("aria-selected", "false");
    t.removeAttribute("data-active");
    t.removeAttribute("data-composite-item-active");
  }
  const keys: [string, string[]][] = [
    ["打开 / 收起对话", ["Ctrl", "L"]],
    ["新对话", ["Ctrl", "N"]],
    ["立即插话", ["Ctrl", "Enter"]],
    ["停止", ["Esc"]],
  ];
  $(d, ".sop-body").append(frag(d, R(
    <div className="settings">
      <nav className="settings-nav" aria-label="设置">
        <a href="#models" className="is-current" aria-current="page"><Plug size={15} strokeWidth={2} />模型服务</a>
        <a href="#agents"><Users size={15} strokeWidth={2} />子 Agent</a>
        <a href="#keys"><Keyboard size={15} strokeWidth={2} />快捷键</a>
      </nav>
      <div className="settings-main">
        <div className="settings-inner">
          <section className="settings-section" id="models">
            <div className="settings-head">
              <h2>模型服务</h2>
              <A.Button variant="outline" color="neutral" size="small" leadingIcon={<Plus size={14} strokeWidth={2} />}>添加服务</A.Button>
            </div>
            <ul className="settings-services">
              <li className="is-current">
                <CircleCheck size={16} strokeWidth={2} className="settings-ok" />
                <span>本机 vLLM</span>
                <code>http://127.0.0.1:8000/v1</code>
                <span className="settings-status">128 ms · 6 个模型</span>
              </li>
              <li>
                <OctagonAlert size={16} strokeWidth={2} className="settings-bad" />
                <span>公司网关</span>
                <code>https://llm.example.internal/v1</code>
                <span className="settings-status settings-bad">连接失败：401 密钥无效</span>
              </li>
            </ul>
            <div className="settings-form">
              <label htmlFor="svc-name">名称</label>
              <A.Input size="small" id="svc-name" defaultValue="本机 vLLM" />
              <label htmlFor="svc-url">地址</label>
              <A.Input size="small" id="svc-url" defaultValue="http://127.0.0.1:8000/v1" />
              <span className="settings-label">密钥</span>
              <div className="settings-key">已保存在本机<A.Button variant="outline" color="neutral" size="small">替换</A.Button></div>
              <span />
              <div className="settings-test">
                <A.Button variant="outline" color="neutral" size="small">测试连接</A.Button>
                <span><CircleCheck size={13} strokeWidth={2} />已连接 · 128 ms · 6 个模型</span>
              </div>
            </div>
            <h3>模型</h3>
            <table className="settings-models">
              <thead><tr><th>模型</th><th>上下文窗口</th><th>最大输出</th><th>读图</th><th>默认</th></tr></thead>
              <tbody>
                {([["qwen3-vl-32b", "128K", "8K", true], ["deepseek-v3.2", "128K", "8K", false], ["glm-4.6", "200K", "16K", false]] as const).map(([m, ctx, max, vision], i) => (
                  <tr key={m}>
                    <td>{m}</td><td>{ctx}</td><td>{max}</td>
                    <td><A.Switch size="small" defaultChecked={vision} aria-label={m + " 读图"} /></td>
                    <td><input type="radio" name="default-model" defaultChecked={i === 0} aria-label={m + " 设为默认"} /></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
          <section className="settings-section" id="agents">
            <div className="settings-head"><h2>子 Agent</h2></div>
            <div className="settings-row">
              <label htmlFor="agent-max">同时运行上限</label>
              <A.NumberField id="agent-max" className="settings-number" defaultValue={3} min={1} max={8} />
              <span className="settings-hint">子 Agent 只写领到的工序，或做只读复核</span>
            </div>
          </section>
          <section className="settings-section" id="keys">
            <div className="settings-head"><h2>快捷键</h2></div>
            <dl className="settings-keys">
              {keys.map(([label, ks]) => (
                <div key={label} style={{ display: "contents" }}>
                  <dt>{label}</dt>
                  <dd>{ks.map((k) => <A.Kbd key={k}>{k}</A.Kbd>)}</dd>
                </div>
              ))}
            </dl>
          </section>
        </div>
      </div>
    </div>,
  )));
  write("settings", d);
}

/* ---------- 5. 状态清单 ---------- */

function states() {
  const d = base("SOP Studio · 对话 · 状态");
  agentWrote(d);
  markAgentCells(d);
  const list = $(d, ".op-list").cloneNode(true) as HTMLElement;
  for (const a of [...list.querySelectorAll(".op-item")]) {
    if (!["A04", "A05", "A06", "A07-1"].includes(a.querySelector("code")?.textContent ?? "")) a.remove();
  }
  const toolbar = $(d, ".op-toolbar").cloneNode(true) as HTMLElement;
  const canvas = $(d, ".op-canvas").cloneNode(true) as HTMLElement;
  const tables = $(canvas, ".sheet-grid--tables");
  const sheet = $(canvas, ".sheet");
  sheet.replaceChildren(tables);

  const app = $(d, ".sop-app");
  app.classList.add("is-states");
  $(d, ".sop-topbar").remove();
  $(d, ".sop-body").remove();

  const frame = (title: string, panel: ReactNode) => (
    <section className="state">
      <h2>{title}</h2>
      <div className="state-frame">{panel}</div>
    </section>
  );
  const starters = (
    <div className="chat-new">
      <P.Starters items={["从路线和 BOM 新建项目", "复审没过的工序都修一下", "把成品 SOP 做成公司模板"]} />
    </div>
  );

  app.append(frag(d, R(
    <div className="states">
      {frame("未配置模型",
        <P.PanelShell title="新对话">
          <P.ChatBody composer={<P.Composer disabled model="未配置模型" vision={false} placeholder="添加模型服务后就能派活" />}>
            <P.Empty />
          </P.ChatBody>
        </P.PanelShell>)}
      {frame("新对话：@ 引用",
        <P.PanelShell title="新对话">
          <P.ChatBody composer={
            <P.Composer header={<P.FocusChip text="工序编审 · A05" />} value="检查 @A0"
              ledger={<P.MentionMenu groups={[
                { label: "工序", rows: [{ code: "A04", name: "装配低通、连接杆组件及TX端口谐振柱" }, { code: "A05", name: "装配端口谐振柱", active: true }, { code: "A06", name: "焊接并清洁焊点" }] },
                { label: "零件", rows: [{ code: "KD900000000006", name: "花形盘头螺钉 M3×8" }] },
                { label: "页面", rows: [{ code: "A05", name: "1/1" }] },
              ]} />} />
          }>
            {starters}
          </P.ChatBody>
        </P.PanelShell>)}
      {frame("运行中：排队插话",
        <P.PanelShell title="A 段扭矩核对">
          <P.ChatBody composer={<P.Composer status="streaming" header={<P.QueueChip text="A06 出完把封面也补上" />} />}>
            <P.UserMsg>检查 A 段的扭矩参数和公司库是否一致</P.UserMsg>
            <P.AgentMsg>
              <P.Think sec={5} />
              <P.ToolGroup title="读取了 A 段 9 个页面" count={9}>
                <P.Tool icon={FileSearch} name="读取页面" arg="A01" />
              </P.ToolGroup>
            </P.AgentMsg>
            <A.Chat.Separator>上下文已整理</A.Chat.Separator>
            <P.AgentMsg>
              <P.Tool state="running" icon={Scale} name="比对公司库" arg="A01–A09" />
              <P.Prose caret><P.Ref>A03</P.Ref> 和 <P.Ref>A04</P.Ref> 一致，正在看 <P.Ref>A05</P.Ref></P.Prose>
            </P.AgentMsg>
          </P.ChatBody>
        </P.PanelShell>)}
      {frame("卡住：等你决定",
        <P.PanelShell title="A 段复审">
          <P.ChatBody composer={<P.Composer ledger={<P.Ledger items={[
            { state: "done", name: "返工 A02–A04" },
            { state: "stuck", name: "修 A09 扭矩", meta: "返工 3/3", reason: "受控 SOP 与公司库扭矩不一致，复审仍不通过" },
            { state: "todo", name: "复审 r10" },
          ]} />} />}>
            <P.UserMsg>按复审意见把 A 段工序都过一遍</P.UserMsg>
            <P.AgentMsg>
              <P.Think sec={9} />
              <P.ToolGroup title="返工 A09" count={6}>
                <P.Tool icon={FileSearch} name="读取页面" arg="A09" />
              </P.ToolGroup>
              <P.Stall text="3 分钟没有进展，连续 4 次读取 A09。" />
            </P.AgentMsg>
          </P.ChatBody>
        </P.PanelShell>)}
      {frame("出错",
        <P.PanelShell title="A10-1 配方">
          <P.ChatBody composer={<P.Composer />}>
            <P.UserMsg>把 A10-1 的配方起草出来</P.UserMsg>
            <P.AgentMsg>
              <P.Tool state="blocked" icon={FilePen} name="起草配方" arg="A10-1" reason="导入还有 2 项待核，先处理待核项" />
              <P.ErrorCard title="连不上 本机 vLLM" detail="connect ECONNREFUSED 127.0.0.1:8000" />
            </P.AgentMsg>
          </P.ChatBody>
        </P.PanelShell>)}
      {frame("拖入文件",
        <P.PanelShell title="新对话">
          <P.ChatBody composer={<P.Composer />}>{starters}</P.ChatBody>
          <P.Drop />
        </P.PanelShell>)}
      <section className="state is-wide">
        <h2>编审页：Agent 写入后的冲突提示</h2>
        <div className="state-editor">
          <div data-slot="list-slot" />
          <div className="state-editor-main">
            <div data-slot="toolbar-slot" />
            <div className="state-editor-callout">
              <A.Callout type="attention" className="chat-stale" action={<A.Button variant="outline" color="neutral" size="small">重新读取</A.Button>}>
                这页刚被 Agent 改过（第 7 轮），重新读取后再改
              </A.Callout>
            </div>
            <div data-slot="canvas-slot" />
          </div>
        </div>
      </section>
    </div>,
  )));
  $(d, "[data-slot=list-slot]").replaceWith(list);
  $(d, "[data-slot=toolbar-slot]").replaceWith(toolbar);
  $(d, "[data-slot=canvas-slot]").replaceWith(canvas);
  write("states", d);
}

working();
focus();
diff();
settings();
states();
