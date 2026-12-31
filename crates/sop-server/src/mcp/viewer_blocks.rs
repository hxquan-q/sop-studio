//! 只读会话所属项目的装配模块，不向 Agent 提供文件或项目选择入口。

use serde::Deserialize;
use serde_json::{Value, json};
use sop_model::ViewerBlockView;

use super::{ApiError, ApiResult, AppState, Ctx, Output, PAGE_BYTES, object, parse, with_store};

pub(super) fn schema() -> Value {
    object(
        json!({
            "offset": {"type": "integer", "minimum": 0, "description": "上次结果中的 next，首次省略"},
            "part": {"type": "integer", "minimum": 0, "description": "上次结果中的 nextPart，首次省略"},
            "snapshot": {"type":"string","description":"续读时照抄上一页的 snapshot，首次省略"}
        }),
        &[],
    )
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Query {
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    part: usize,
    snapshot: Option<String>,
}

pub(super) async fn execute(state: &AppState, ctx: &Ctx, args: Value) -> ApiResult<Output> {
    let query: Query = parse(args)?;
    let ctx = ctx.clone();
    let reader = with_store(state, move |store| {
        ctx.still_open(store)?;
        Ok(store.viewer_block_reader(ctx.project()?))
    })
    .await?;
    // 原件校验和模块展开不占用服务端的存储锁。
    tokio::task::spawn_blocking(move || {
        let (step, count, snapshot, blocks) = reader.read(query.offset)?;
        if (query.offset != 0 || query.part != 0 || query.snapshot.is_some())
            && query.snapshot.as_deref() != Some(&snapshot)
        {
            return Err(ApiError::bad_request(
                "续读依据缺失或模块、认定行已变化，请从首页重新读取",
            ));
        }
        let mut result = page(count, blocks, query);
        result["snapshot"] = json!(snapshot);
        result["imported"] = json!(step.is_some());
        result["stepSha256"] = json!(step);
        Ok(Output::json(result))
    })
    .await
    .map_err(|e| ApiError::internal(format!("模块查询中断：{e}")))?
}

fn page(count: usize, views: impl Iterator<Item = ViewerBlockView>, query: Query) -> Value {
    let mut blocks = Vec::new();
    let mut used = 0;
    let mut next = None;
    let mut next_part = 0;
    'page: for (index, view) in (query.offset..count).zip(views) {
        let block = view.block;
        let (mut paths, mut rows) = (block.paths.as_slice(), view.bom_rows.as_slice());
        let mut part = 0;
        while !paths.is_empty() || !rows.is_empty() {
            // 单个模块也可能超过文本上限。为名称、编号、转义和外层字段预留空间。
            let mut remaining = PAGE_BYTES - 4096;
            let n = paths
                .iter()
                .take_while(|path| {
                    let size = path.len() + 3;
                    if size > remaining {
                        return false;
                    }
                    remaining -= size;
                    true
                })
                .count();
            let m = rows.len().min(remaining / 11);
            if index != query.offset || part >= query.part {
                let item = json!({
                    "id":block.id,"name":block.name,"part":part,
                    "paths":&paths[..n],"bomRows":&rows[..m],
                });
                used += item.to_string().len() + 1;
                if used > PAGE_BYTES - 512 {
                    next = Some(index);
                    next_part = part;
                    break 'page;
                }
                blocks.push(item);
            }
            paths = &paths[n..];
            rows = &rows[m..];
            part += 1;
        }
    }
    json!({"blockCount":count,"blocks":blocks,"next":next,"nextPart":next_part})
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_model::ViewerBlock;
    use std::cell::Cell;

    #[test]
    fn large_module_preserves_order_and_only_expands_the_requested_page()
    -> Result<(), Box<dyn std::error::Error>> {
        let paths: Vec<_> = (1..=12000).map(|n| format!("1/{n}")).collect();
        let rows: Vec<u32> = (1..=6000).collect();
        let visited = Cell::new(0);
        let views = |offset| {
            (offset..4096).map(|i| {
                visited.set(visited.get() + 1);
                ViewerBlockView {
                    block: ViewerBlock {
                        id: format!("b{i}"),
                        name: "单元".into(),
                        paths: paths.clone(),
                    },
                    bom_rows: rows.clone(),
                }
            })
        };
        let mut query = Query {
            offset: 2000,
            part: 0,
            snapshot: None,
        };
        let mut all_paths = Vec::new();
        let mut all_rows = Vec::new();
        let mut pieces = 0;
        while query.offset == 2000 {
            visited.set(0);
            let result = page(4096, views(query.offset), query);
            assert!(result.to_string().len() <= PAGE_BYTES);
            assert!(visited.get() <= 2);
            assert_eq!(result["blockCount"], 4096);
            for item in result["blocks"].as_array().ok_or("未返回模块")? {
                if item["id"] == "b2000" {
                    assert_eq!(item["part"], pieces);
                    pieces += 1;
                    all_paths.extend(serde_json::from_value::<Vec<String>>(
                        item["paths"].clone(),
                    )?);
                    all_rows.extend(serde_json::from_value::<Vec<u32>>(item["bomRows"].clone())?);
                }
            }
            query = Query {
                offset: serde_json::from_value(result["next"].clone())?,
                part: serde_json::from_value(result["nextPart"].clone())?,
                snapshot: None,
            };
            assert!(pieces < 10);
        }
        assert!(pieces > 1);
        assert_eq!(all_paths, paths);
        assert_eq!(all_rows, rows);
        Ok(())
    }
}
