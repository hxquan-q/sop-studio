import http from "node:http";

const port = Number(process.env.MOCK_LLM_PORT ?? 8788);

function contentText(content) {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) return content.map(contentText).join("\n");
  if (content && typeof content === "object") {
    if (typeof content.text === "string") return content.text;
    if (typeof content.content === "string" || Array.isArray(content.content)) return contentText(content.content);
    return JSON.stringify(content);
  }
  return "";
}

function replyFor(messages) {
  const prompt = messages
    .map((message) => `${message.role ?? ""}: ${contentText(message.content)}`)
    .join("\n");
  if (process.env.MOCK_LLM_DEBUG === "1") {
    console.log(`[mock] roles=${messages.map((message) => message.role ?? "unknown").join(",")}`);
    console.log(`[mock] prompt=${prompt.slice(0, 300)}`);
  }

  if (prompt.includes("工艺路线表格解析器")) {
    return JSON.stringify([
      {
        op_code: "OP10",
        op_name: "合成支架装配",
        is_key: false,
        std: "合成装配标准",
        steps: ["放置支架", "安装固定螺钉"],
        materials: [{ code: "SYN-BRACKET", name: "合成铝合金支架", qty: 1 }],
        tools: [],
        mutual_checks: [],
        self_checks: ["检查支架贴合"],
        notes: [],
        params: [],
      },
    ]);
  }

  if (prompt.includes("装配工艺工程师") && prompt.includes("待指派物料")) {
    return JSON.stringify([
      {
        code: "SYN-SCREW",
        op_code: "OP10",
        reason: "用于该工序的支架固定",
      },
    ]);
  }

  if (prompt.includes("装配工艺文件编写助手") && prompt.includes("输出 {\"instructions_text\"")) {
    return JSON.stringify({
      instructions_text:
        "1、取用合成铝合金支架(SYN-BRACKET) × 1 件和合成安装螺钉(SYN-SCREW) × 2 个。\n" +
        "2、放置支架并安装固定螺钉，检查支架贴合。",
    });
  }

  if (prompt.includes("装配工艺文件编写助手")) {
    return JSON.stringify({
      reply: "已根据工程师意见形成完整修改稿，可使用 /adopt 采纳。",
      instructions_text:
        "1、取用合成铝合金支架(SYN-BRACKET) × 1 件和合成安装螺钉(SYN-SCREW) × 2 个。\n" +
        "2、放置支架并安装固定螺钉，检查支架贴合。",
    });
  }

  return JSON.stringify({ error: "No canned response matched this synthetic test prompt." });
}

function sendCompletion(res, content, stream) {
  if (!stream) {
    res.writeHead(200, { "content-type": "application/json; charset=utf-8" });
    res.end(
      JSON.stringify({
        id: "synthetic-e2e",
        object: "chat.completion",
        created: Math.floor(Date.now() / 1000),
        model: "synthetic-mock",
        choices: [{ index: 0, message: { role: "assistant", content }, finish_reason: "stop" }],
      }),
    );
    return;
  }

  res.writeHead(200, {
    "content-type": "text/event-stream; charset=utf-8",
    "cache-control": "no-cache",
    connection: "keep-alive",
  });
  const chunks = Array.from(content).reduce((parts, character) => {
    const last = parts.at(-1);
    if (!last || Array.from(last).length >= 24) parts.push(character);
    else parts[parts.length - 1] = last + character;
    return parts;
  }, []);
  for (const chunk of chunks) {
    res.write(`data: ${JSON.stringify({ choices: [{ index: 0, delta: { content: chunk } }] })}\n\n`);
  }
  res.end("data: [DONE]\n\n");
}

const server = http.createServer(async (req, res) => {
  if (req.method === "GET" && req.url === "/health") {
    res.writeHead(200, { "content-type": "text/plain; charset=utf-8" });
    res.end("synthetic mock ready\n");
    return;
  }
  if (req.method !== "POST" || !req.url?.endsWith("/chat/completions")) {
    res.writeHead(404, { "content-type": "text/plain; charset=utf-8" });
    res.end("not found\n");
    return;
  }

  try {
    let raw = "";
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const content = replyFor(Array.isArray(body.messages) ? body.messages : []);
    sendCompletion(res, content, body.stream === true);
  } catch (error) {
    res.writeHead(400, { "content-type": "application/json; charset=utf-8" });
    res.end(JSON.stringify({ error: error instanceof Error ? error.message : String(error) }));
  }
});

server.listen(port, "127.0.0.1", () => {
  console.log(`synthetic mock LLM listening on http://127.0.0.1:${port}`);
});
