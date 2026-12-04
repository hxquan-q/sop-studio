//! 组织发给模型的提问，并从回复里取出建议或配方草案。

use serde::Deserialize;
use serde_json::{Value, json};
use sop_model::{FieldRef, OperationKind, Parameter, Source};
use sop_store::{ProposalDraft, RecipeMaterial, RecipeUpdate};

use crate::{AGENT_AUTHOR, AgentError, AskContext};

/// 模型一轮回复里可用的结论。
#[derive(Debug, Clone)]
pub enum Reply {
    /// 改一个位置，登记为待工程师处理的建议。
    Proposal(ProposalDraft),
    /// 整道工序的配方草案，交工程师在编辑器里核对后以本人名义保存。
    Recipe(RecipeUpdate),
    /// 没有有依据的修改。
    Declined(String),
}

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
    let history = if ctx.history.is_empty() {
        String::new()
    } else {
        let turns = ctx
            .history
            .iter()
            .enumerate()
            .map(|(i, h)| {
                format!(
                    "第 {} 轮\n工程师：{}\n你的回复：{}\n结果：{}",
                    i + 1,
                    h.question,
                    h.reply,
                    h.outcome
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        format!("本页此前的问答（页面配方以下方当前内容为准）：\n{turns}\n\n")
    };

    let text = format!(
        "你在协助工艺工程师编审一张作业指导书工序页。你的结论由工程师决定是否采用；\
你不能修改文件，也不能签署。\n\
需要核对资料时调用 lookup 工具（参数 query：料号、名称、参数名、工序号、BOM 行号或关键词），\
它返回本项目登记的工序路线、各页配方、生产 BOM 行、CAD 实例候选、导入待核发现和公司库。\
结论只能依据页面配方、lookup 结果和随附配图，不要编造料号、数量或参数。\n\n\
{history}\
工程师的问题：\n{question}\n\n\
页面配方（JSON）：\n{page}\n\n\
可修改的位置（target 必须原样照抄其中一个）：\n{fields}\n\
文字段与工具表里 index/seq 等于现有条数的位置用于追加新条目。\n\n\
{images}{missing}\n\n\
回复格式：先用几句中文回答问题并说明依据，最后给出一个 json 代码块，三选一：\n\
1. 改一个位置：\n\
```json\n\
{{\"target\": <上面的一个 target>, \"after\": \"新值，写法与现值一致\", \
\"rationale\": \"一句话理由\", \"sources\": [{{\"kind\": \"controlledSop|bom|routing|cad|drawing|engineer|companyStandard\", \
\"reference\": \"出处位置\"}}]}}\n\
```\n\
2. 起草或重写整道工序的配方（本页物料、步骤或参数缺失时用这一种）：\n\
```json\n\
{{\"recipe\": {{\"basis\": \"工序类别、防护和步骤的依据\", \
\"kind\": \"prefabrication|assembly|inspection|testing|packing|repair|other\", \
\"hsf\": false, \"esd\": false, \"noNewMaterial\": false, \
\"steps\": [\"步骤原文\"], \
\"materials\": [\
{{\"kind\": \"bom\", \"bomRow\": 79, \"name\": \"本页或原件中的物料名称\", \"quantity\": {{\"kind\": \"count\", \"value\": 4}}, \
\"basis\": {{\"kind\": \"controlledSop\", \"reference\": \"出处位置\"}}}}, \
{{\"kind\": \"restated\", \"operationId\": \"前序预制工序号\", \"name\": \"预制件名称\", \"count\": 1, \
\"basis\": {{\"kind\": \"controlledSop\", \"reference\": \"出处位置\"}}}}], \
\"parameters\": [{{\"name\": \"参数名\", \"value\": \"值及公差\", \"unit\": \"单位\", \
\"sources\": [{{\"kind\": \"controlledSop\", \"reference\": \"出处位置\"}}]}}]}}}}\n\
```\n\
配方规则：bomRow 是 lookup 返回的 bomLine 行号；本页已有的物料名称照原样写进 name，省略时用 BOM 名称；BOM 数量是整机用量，quantity 是本工序用量，\
两者不同，本工序用量要有工艺证据，没有就不要写这一行；按计量的写 {{\"kind\": \"measured\", \"value\": 0.5, \"unit\": \"g\"}}，\
适量写 {{\"kind\": \"asNeeded\"}}。前序预制工序做好的组件整件装入时用 restated，不要当 BOM 投料重复计。\
本工序确实不投料时 materials 为空并把 noNewMaterial 设为 true。hsf/esd 只有资料写明才设为 true。\n\
3. 找不到有依据的修改时，代码块只写 {{\"decline\": \"原因\"}}。"
    );

    let mut blocks = vec![json!({"type": "text", "text": text})];
    for image in &ctx.images {
        blocks.push(json!({"type": "image", "mimeType": image.mime_type, "data": image.data}));
    }
    blocks
}

#[derive(Deserialize)]
struct FieldReply {
    target: FieldRef,
    after: String,
    rationale: String,
    #[serde(default)]
    sources: Vec<Source>,
}

/// 配方草案，署名由工程师保存时填写。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecipeReply {
    basis: String,
    kind: OperationKind,
    #[serde(default)]
    hsf: bool,
    #[serde(default)]
    esd: bool,
    #[serde(default)]
    no_new_material: bool,
    steps: Vec<String>,
    #[serde(default)]
    materials: Vec<RecipeMaterial>,
    #[serde(default)]
    parameters: Vec<Parameter>,
}

/// 从回复里取最后一个 JSON 代码块，解析成建议、配方草案或拒答。
pub fn parse_reply(ctx: &AskContext, text: &str) -> Result<Reply, AgentError> {
    let body = last_json_block(text)
        .ok_or_else(|| AgentError::Reply("回复末尾没有 JSON 代码块".to_owned()))?;
    let mut value: Value =
        serde_json::from_str(body).map_err(|e| AgentError::Reply(format!("JSON 无法解析：{e}")))?;
    if let Some(reason) = value.get("decline") {
        return Ok(Reply::Declined(
            reason.as_str().unwrap_or("未说明原因").to_owned(),
        ));
    }
    if let Some(recipe) = value.get_mut("recipe") {
        let r: RecipeReply = serde_json::from_value(recipe.take())
            .map_err(|e| AgentError::Reply(format!("配方草案缺少字段或格式不对：{e}")))?;
        return Ok(Reply::Recipe(RecipeUpdate {
            by: AGENT_AUTHOR.to_owned(),
            base_version: None,
            basis: r.basis,
            kind: r.kind,
            hsf: r.hsf,
            esd: r.esd,
            no_new_material: r.no_new_material,
            steps: r.steps,
            materials: r.materials,
            parameters: r.parameters,
        }));
    }
    let reply: FieldReply = serde_json::from_value(value)
        .map_err(|e| AgentError::Reply(format!("建议缺少字段或格式不对：{e}")))?;
    if !ctx.fields.iter().any(|f| f.target == reply.target) {
        return Err(AgentError::Reply(format!(
            "建议的位置 {} 不在可修改范围内",
            serde_json::to_string(&reply.target).unwrap_or_default()
        )));
    }
    Ok(Reply::Proposal(ProposalDraft {
        page_id: ctx.page_id.clone(),
        target: reply.target,
        after: reply.after,
        rationale: reply.rationale,
        sources: reply.sources,
        author: AGENT_AUTHOR.to_owned(),
    }))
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
    use crate::lookup::Facts;
    use sop_model::{HeaderField, Page, TextSection};
    use sop_store::EditableField;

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
            history: Vec::new(),
        })
    }

    #[test]
    fn takes_last_json_block() -> TestResult {
        let text = "先看了 ```json\n{\"decline\":\"草稿\"}\n``` 后来确认：\n```json\n\
{\"target\":{\"kind\":\"text\",\"section\":\"steps\",\"index\":0},\"after\":\"放置支架并对齐基准孔\",\
\"rationale\":\"补充定位\",\"sources\":[{\"kind\":\"controlledSop\",\"reference\":\"工序二 A11\"}]}\n```";
        let Reply::Proposal(draft) = parse_reply(&ctx()?, text)? else {
            return Err("应解析为建议".into());
        };
        assert_eq!(draft.after, "放置支架并对齐基准孔");
        assert_eq!(draft.author, AGENT_AUTHOR);
        assert_eq!(draft.sources.len(), 1);
        Ok(())
    }

    #[test]
    fn reads_decline_and_rejects_unknown_target_and_prose() -> TestResult {
        let ctx = ctx()?;
        let declined = parse_reply(&ctx, "```json\n{\"decline\":\"没有依据\"}\n```");
        assert!(matches!(declined, Ok(Reply::Declined(r)) if r == "没有依据"));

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

    #[test]
    fn reads_recipe_draft_and_signs_as_agent() -> TestResult {
        let text = "按受控原件补齐。\n```json\n{\"recipe\":{\"basis\":\"受控原件 OP2\",\"kind\":\"assembly\",\
\"steps\":[\"放置支架\",\"拧紧螺钉\"],\
\"materials\":[{\"kind\":\"bom\",\"bomRow\":79,\"quantity\":{\"kind\":\"count\",\"value\":4},\
\"basis\":{\"kind\":\"controlledSop\",\"reference\":\"OP2!AD4\"}},\
{\"kind\":\"restated\",\"operationId\":\"OP1\",\"name\":\"支架组件\",\"count\":1,\
\"basis\":{\"kind\":\"controlledSop\",\"reference\":\"OP2!Q4\"}}],\
\"parameters\":[{\"name\":\"扭矩\",\"value\":\"1.2±0.1\",\"unit\":\"N·m\",\
\"sources\":[{\"kind\":\"controlledSop\",\"reference\":\"OP2!M38\"}]}]}}\n```";
        let Reply::Recipe(recipe) = parse_reply(&ctx()?, text)? else {
            return Err("应解析为配方草案".into());
        };
        assert_eq!(recipe.by, AGENT_AUTHOR);
        assert_eq!(recipe.steps.len(), 2);
        assert!(!recipe.hsf && !recipe.no_new_material);
        assert!(matches!(
            recipe.materials.first(),
            Some(RecipeMaterial::Bom { bom_row: 79, .. })
        ));
        assert!(matches!(
            recipe.materials.get(1),
            Some(RecipeMaterial::Restated { count: 1, .. })
        ));
        assert_eq!(recipe.parameters.len(), 1);

        let broken = "```json\n{\"recipe\":{\"kind\":\"assembly\",\"steps\":[]}}\n```";
        assert!(matches!(
            parse_reply(&ctx()?, broken),
            Err(AgentError::Reply(_))
        ));
        Ok(())
    }
}
