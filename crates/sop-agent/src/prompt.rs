//! 组织发给模型的提问，并从回复里取出建议。

use serde::Deserialize;
use serde_json::{Value, json};
use sop_model::{FieldRef, Source};
use sop_store::ProposalDraft;

use crate::{AGENT_AUTHOR, AgentError, AskContext};

/// 组织一次提问的内容块：说明文字在前，配图随后。
pub(crate) fn build(ctx: &AskContext, question: &str) -> Vec<Value> {
    let page = serde_json::to_string(&ctx.page).unwrap_or_default();
    let fields = ctx
        .fields
        .iter()
        .map(|f| {
            format!(
                "- {} 现值：{}",
                serde_json::to_string(&f.target).unwrap_or_default(),
                serde_json::to_string(&f.value).unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let images = if ctx.images.is_empty() {
        "本页没有附图，不要描述图中内容。".to_owned()
    } else {
        let ids: Vec<&str> = ctx.images.iter().map(|i| i.panel_id.as_str()).collect();
        format!("随附配图按顺序对应面板：{}。", ids.join("、"))
    };
    let missing = if ctx.missing_images.is_empty() {
        String::new()
    } else {
        format!(
            "\n以下面板的配图读不到，不要声称看过：{}。",
            ctx.missing_images.join("、")
        )
    };

    let text = format!(
        "你在协助工艺工程师审阅一张作业指导书工序页。你只能提出一条修改建议，\
由工程师决定是否采纳；你不能修改文件，也不能签署。\n\
需要核对资料时调用 lookup 工具（参数 query：料号、名称、参数名、工序号或关键词），\
它返回本项目和公司库登记的事实。建议只能依据页面配方、lookup 结果和随附配图。\n\n\
工程师的问题：\n{question}\n\n\
页面配方（JSON）：\n{page}\n\n\
可修改的位置（target 必须原样照抄其中一个）：\n{fields}\n\
文字段与工具表里 index/seq 等于现有条数的位置用于追加新条目。\n\n\
{images}{missing}\n\n\
回复格式：先用两三句中文说明依据，最后给出一个 json 代码块：\n\
```json\n\
{{\"target\": <上面的一个 target>, \"after\": \"新值，写法与现值一致\", \
\"rationale\": \"一句话理由\", \"sources\": [{{\"kind\": \"controlledSop|bom|cad|drawing|engineer|companyStandard\", \
\"reference\": \"出处位置\"}}]}}\n\
```\n\
找不到有依据的修改时，代码块只写 {{\"decline\": \"原因\"}}。"
    );

    let mut blocks = vec![json!({"type": "text", "text": text})];
    for image in &ctx.images {
        blocks.push(json!({"type": "image", "mimeType": image.mime_type, "data": image.data}));
    }
    blocks
}

#[derive(Deserialize)]
struct Reply {
    target: FieldRef,
    after: String,
    rationale: String,
    #[serde(default)]
    sources: Vec<Source>,
}

/// 从回复里取最后一个 JSON 代码块，解析成待登记的建议。
pub fn parse_reply(ctx: &AskContext, text: &str) -> Result<ProposalDraft, AgentError> {
    let body = last_json_block(text)
        .ok_or_else(|| AgentError::Reply("回复末尾没有 JSON 代码块".to_owned()))?;
    let value: Value =
        serde_json::from_str(body).map_err(|e| AgentError::Reply(format!("JSON 无法解析：{e}")))?;
    if let Some(reason) = value.get("decline") {
        return Err(AgentError::Declined(
            reason.as_str().unwrap_or("未说明原因").to_owned(),
        ));
    }
    let reply: Reply = serde_json::from_value(value)
        .map_err(|e| AgentError::Reply(format!("建议缺少字段或格式不对：{e}")))?;
    if !ctx.fields.iter().any(|f| f.target == reply.target) {
        return Err(AgentError::Reply(format!(
            "建议的位置 {} 不在可修改范围内",
            serde_json::to_string(&reply.target).unwrap_or_default()
        )));
    }
    Ok(ProposalDraft {
        page_id: ctx.page_id.clone(),
        target: reply.target,
        after: reply.after,
        rationale: reply.rationale,
        sources: reply.sources,
        author: AGENT_AUTHOR.to_owned(),
    })
}

/// 最后一个 ```json（或不带语言名但以 `{` 开头的）代码块；没有代码块时取
/// 第一个 `{` 到最后一个 `}`。
fn last_json_block(text: &str) -> Option<&str> {
    let mut found = None;
    let mut rest = text;
    while let Some(open) = rest.find("```") {
        let after = &rest[open + 3..];
        let Some(close) = after.find("```") else {
            break;
        };
        let block = &after[..close];
        let (lang, body) = block.split_once('\n').unwrap_or(("", block));
        let lang = lang.trim();
        if lang.eq_ignore_ascii_case("json")
            || (lang.is_empty() && body.trim_start().starts_with('{'))
        {
            found = Some(body.trim());
        }
        rest = &after[close + 3..];
    }
    found.or_else(|| {
        let start = text.find('{')?;
        let end = text.rfind('}')?;
        (start < end).then(|| &text[start..=end])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditableField;
    use crate::lookup::Facts;
    use sop_model::{HeaderField, Page, TextSection};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn ctx() -> Result<AskContext, Box<dyn std::error::Error>> {
        let page: Page = serde_json::from_value(json!({
            "id": "OP2", "operationId": "OP2", "sheetName": "工序二", "layoutId": "l",
            "header": {"product": "示例", "operationCode": "OP2", "operationName": "装配支架",
                       "hsf": false, "esd": false, "keyStation": false},
            "materials": [], "steps": ["放置支架"], "mutualCheck": [], "selfCheck": [],
            "notes": [], "technicalRequirements": [], "parameters": [], "tools": [],
            "panels": [], "callouts": [], "overrides": [],
            "document": {"number": "D-1", "templateNo": "T", "page": 1, "pages": 1},
            "signoff": {}, "history": []
        }))?;
        Ok(AskContext {
            project_id: "demo".into(),
            page_id: "OP2".into(),
            page,
            fields: vec![
                EditableField {
                    target: FieldRef::Text {
                        section: TextSection::Steps,
                        index: Some(0),
                    },
                    value: "放置支架".into(),
                },
                EditableField {
                    target: FieldRef::Header {
                        field: HeaderField::OperationName,
                    },
                    value: "装配支架".into(),
                },
            ],
            images: Vec::new(),
            missing_images: Vec::new(),
            facts: Facts::default(),
        })
    }

    #[test]
    fn takes_last_json_block() -> TestResult {
        let text = "先看了 ```json\n{\"decline\":\"草稿\"}\n``` 后来确认：\n```json\n\
{\"target\":{\"kind\":\"text\",\"section\":\"steps\",\"index\":0},\"after\":\"放置支架并对齐基准孔\",\
\"rationale\":\"补充定位\",\"sources\":[{\"kind\":\"controlledSop\",\"reference\":\"工序二 A11\"}]}\n```";
        let draft = parse_reply(&ctx()?, text)?;
        assert_eq!(draft.after, "放置支架并对齐基准孔");
        assert_eq!(draft.author, AGENT_AUTHOR);
        assert_eq!(draft.sources.len(), 1);
        Ok(())
    }

    #[test]
    fn rejects_decline_unknown_target_and_prose() -> TestResult {
        let ctx = ctx()?;
        let declined = parse_reply(&ctx, "```json\n{\"decline\":\"没有依据\"}\n```");
        assert!(matches!(declined, Err(AgentError::Declined(r)) if r == "没有依据"));

        let signoff = "```json\n{\"target\":{\"kind\":\"signoff\",\"role\":\"approver\"},\
\"after\":\"某人\",\"rationale\":\"x\"}\n```";
        assert!(matches!(
            parse_reply(&ctx, signoff),
            Err(AgentError::Reply(_))
        ));

        assert!(matches!(
            parse_reply(&ctx, "我觉得没问题。"),
            Err(AgentError::Reply(_))
        ));
        Ok(())
    }
}
