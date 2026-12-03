//! `lookup` 工具：Rebon 经 MCP（stdio，每行一条 JSON-RPC）查询本次提问的登记事实。
//!
//! 事实只来自提问前写好的 `facts.json`，服务进程不打开存储，也不写任何文件。

use std::io::{BufRead, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::AgentError;

/// 单次查询最多返回的条数。
const MAX_HITS: usize = 50;

/// 一条可查询的事实。`text` 是条目原文的 JSON。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fact {
    pub kind: String,
    pub key: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Facts {
    pub facts: Vec<Fact>,
}

impl Facts {
    /// 登记一条事实。
    pub fn push(
        &mut self,
        kind: &str,
        key: &str,
        value: &impl Serialize,
    ) -> Result<(), AgentError> {
        self.facts.push(Fact {
            kind: kind.to_owned(),
            key: key.to_owned(),
            text: serde_json::to_string(value)?,
        });
        Ok(())
    }

    /// 按空格分词，全部词都出现在键或原文里的条目算命中，不分大小写。
    pub fn search(&self, query: &str) -> Vec<&Fact> {
        let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if terms.is_empty() {
            return Vec::new();
        }
        self.facts
            .iter()
            .filter(|f| {
                let hay = format!("{} {} {}", f.kind, f.key, f.text).to_lowercase();
                terms.iter().all(|t| hay.contains(t.as_str()))
            })
            .take(MAX_HITS)
            .collect()
    }
}

/// 读事实文件并在给定的输入输出上提供 MCP 服务，直到输入结束。
pub fn serve_lookup(
    facts_path: &Path,
    input: impl BufRead,
    mut output: impl Write,
) -> Result<(), AgentError> {
    let facts: Facts = serde_json::from_slice(&std::fs::read(facts_path)?)?;
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            write_line(
                &mut output,
                &json!({"jsonrpc": "2.0", "id": null,
                        "error": {"code": -32700, "message": "无法解析的请求"}}),
            )?;
            continue;
        };
        // 没有 id 的是通知，不回复。
        let Some(id) = message.get("id").cloned() else {
            continue;
        };
        let method = message["method"].as_str().unwrap_or_default();
        let reply = match handle(&facts, method, &message["params"]) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, text)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}})
            }
        };
        write_line(&mut output, &reply)?;
    }
    Ok(())
}

fn handle(facts: &Facts, method: &str, params: &Value) -> Result<Value, (i32, String)> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").cloned()
                .unwrap_or_else(|| json!("2025-06-18")),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "sop-studio", "version": env!("CARGO_PKG_VERSION")},
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": [{
            "name": "lookup",
            "description": "查询本项目和公司库登记的事实：工序路线、各工序页的物料与参数、\
                            生产 BOM 行（bomLine，数量是整机用量）、CAD 实例候选（cadCandidate）、\
                            导入时的待核发现（ingestFinding）、标准、工具、标准步骤句、标准件和耗材。\
                            按空格分词，全部命中才返回。",
            "inputSchema": {
                "type": "object",
                "properties": {"query": {
                    "type": "string",
                    "description": "料号、名称、参数名、工序号或关键词",
                }},
                "required": ["query"],
            },
        }]})),
        "tools/call" => {
            if params["name"] != "lookup" {
                return Err((-32602, format!("没有工具 {}", params["name"])));
            }
            let query = params["arguments"]["query"].as_str().unwrap_or_default();
            let hits = facts.search(query);
            let text = if query.trim().is_empty() {
                "请给出 query：料号、名称、参数名、工序号或关键词。".to_owned()
            } else if hits.is_empty() {
                format!("没有找到与「{query}」相关的登记事实。")
            } else {
                hits.iter()
                    .map(|f| format!("[{}] {}: {}", f.kind, f.key, f.text))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Ok(json!({"content": [{"type": "text", "text": text}], "isError": false}))
        }
        _ => Err((-32601, format!("不支持 {method}"))),
    }
}

fn write_line(output: &mut impl Write, value: &Value) -> Result<(), AgentError> {
    serde_json::to_writer(&mut *output, value)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn answers_list_call_and_unknown_methods() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("facts.json");
        let mut facts = Facts::default();
        facts.push("material", "OP2 M-002 支架", &json!({"qty": 4}))?;
        facts.push("standard", "", &json!({"name": "通用装配规范"}))?;
        std::fs::write(&path, serde_json::to_vec(&facts)?)?;

        let input = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"lookup","arguments":{"query":"m-002 支架"}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"lookup","arguments":{"query":"不存在"}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"resources/list"}"#,
        ]
        .join("\n");
        let mut out = Vec::new();
        serve_lookup(&path, input.as_bytes(), &mut out)?;
        let replies: Vec<Value> = String::from_utf8(out)?
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;

        assert_eq!(replies.len(), 5, "通知不回复");
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(replies[1]["result"]["tools"][0]["name"], "lookup");
        let hit = replies[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(
            hit.contains("M-002") && !hit.contains("通用装配规范"),
            "{hit}"
        );
        let miss = replies[3]["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(miss.starts_with("没有找到"), "{miss}");
        assert_eq!(replies[4]["error"]["code"], -32601);
        Ok(())
    }
}
