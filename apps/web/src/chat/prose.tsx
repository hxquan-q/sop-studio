import type { ReactNode } from "react";

type Node =
  | { kind: "p"; lines: string[] }
  | { kind: "ul" | "ol"; items: string[] }
  | { kind: "h"; text: string }
  | { kind: "code"; text: string };

const BULLET = /^\s*[-*•]\s+/;
const NUMBER = /^\s*\d+[.)、]\s+/;
const HEADING = /^#{1,4}\s+/;
const FENCE = /^\s*```/;

/** Agent 回复里常见的几种写法：段落、列表、标题、代码块。其余照原文显示，不解释 HTML。 */
export function parseProse(text: string): Node[] {
  const nodes: Node[] = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i] ?? "";
    const last = nodes.at(-1);
    if (FENCE.test(line)) {
      const body: string[] = [];
      for (i++; i < lines.length && !FENCE.test(lines[i] ?? ""); i++) body.push(lines[i] ?? "");
      nodes.push({ kind: "code", text: body.join("\n") });
    } else if (HEADING.test(line)) {
      nodes.push({ kind: "h", text: line.replace(HEADING, "") });
    } else if (BULLET.test(line) || NUMBER.test(line)) {
      const kind = BULLET.test(line) ? "ul" : "ol";
      const item = line.replace(kind === "ul" ? BULLET : NUMBER, "");
      if (last?.kind === kind) last.items.push(item);
      else nodes.push({ kind, items: [item] });
    } else if (!line.trim()) {
      nodes.push({ kind: "p", lines: [] });
    } else if (last?.kind === "p") {
      last.lines.push(line);
    } else {
      nodes.push({ kind: "p", lines: [line] });
    }
  }
  return nodes.filter((n) => n.kind !== "p" || n.lines.length > 0);
}

/** 行内的 `代码` 和 **加粗**。 */
function inline(text: string): ReactNode[] {
  const out: ReactNode[] = [];
  let last = 0;
  for (const match of text.matchAll(/`([^`\n]+)`|\*\*([^*\n]+)\*\*/g)) {
    const at = match.index;
    if (at > last) out.push(text.slice(last, at));
    out.push(match[1] !== undefined
      ? <code className="chat-ref" key={at}>{match[1]}</code>
      : <strong key={at}>{match[2]}</strong>);
    last = at + match[0].length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

/** 正在写的回复末尾带光标。 */
export function Prose({ text, caret }: { text: string; caret?: boolean }) {
  const nodes = parseProse(text);
  const cursor = caret ? <span className="chat-caret" aria-hidden="true" /> : null;
  return (
    <div className="chat-prose">
      {nodes.map((node, i) => {
        const tail = i === nodes.length - 1 ? cursor : null;
        switch (node.kind) {
          case "p":
            return <p key={i}>{node.lines.map((line, j) => <span key={j}>{j > 0 && <br />}{inline(line)}</span>)}{tail}</p>;
          case "h":
            return <h4 key={i}>{inline(node.text)}{tail}</h4>;
          case "code":
            return <pre key={i}><code>{node.text}</code>{tail}</pre>;
          case "ul":
          case "ol": {
            const List = node.kind;
            return (
              <List key={i}>
                {node.items.map((item, j) => <li key={j}>{inline(item)}{j === node.items.length - 1 && tail}</li>)}
              </List>
            );
          }
        }
      })}
      {nodes.length === 0 && cursor}
    </div>
  );
}
