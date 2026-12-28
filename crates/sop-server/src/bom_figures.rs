//! 不经对话按 BOM 行出图，供命令行使用。判定和画法就是 `cad_bom_views` 那一套，图片不登记到项目。

use std::error::Error;
use std::path::Path;

use serde_json::{Value, json};
use sop_model::{BomLineReview, StudioArtifact};
use sop_store::Store;

use crate::mcp::cad_preview::{Claims, bom_views};
use crate::renders;

pub struct BomFigures {
    /// 请求的行，出图就按这份判定。
    pub rows: Vec<BomLineReview>,
    /// 与 `cad_bom_views` 的结果相同：`rows` 是各行判定，`views` 与 `figures` 一一对应。
    pub summary: Value,
    pub figures: Vec<(StudioArtifact, Vec<u8>)>,
}

/// 画出 `rows` 里对得上的行，或单看 `candidate` 这一行的候选。没有可画的行时不打开模型。
pub fn draw_bom_rows(
    store: &Store,
    solidcraft: &Path,
    project: &str,
    rows: Vec<u32>,
    candidate: Option<u32>,
    context: Vec<String>,
    stage: &dyn Fn(&str),
) -> Result<BomFigures, Box<dyn Error>> {
    let asked: Vec<u32> = rows.iter().copied().chain(candidate).collect();
    let args = bom_views::Args::new(rows, candidate, context)?;
    let report = store.bom_review_report(project)?;
    let mut rows = report.rows.clone();
    let sha256 = report.step_sha256.clone();
    let (mut summary, figures) = match bom_views::listing(&args, &report)? {
        Some(listed) => (listed, Vec::new()),
        None => {
            let (step, _) = store.step_source(project)?;
            let claims = Claims::load(store, project)?;
            let mut slot = None;
            let work = renders::work_dir(store);
            let open =
                renders::acquire(&mut slot, solidcraft, &step, &sha256, &work, stage, &|| {
                    None
                })
                .map_err(|e| e.to_string())?;
            stage("出图");
            let drawn = bom_views::draw(
                &mut open.renderer,
                args,
                report,
                project,
                &claims,
                bom_views::MAX_DETAILS,
            )?;
            verify_snapshot(store, project, &sha256, &rows)?;
            drawn
        }
    };
    rows.retain(|row| asked.contains(&row.bom_row));
    summary["stepSha256"] = json!(sha256);
    Ok(BomFigures {
        rows,
        summary,
        figures,
    })
}

/// 打开模型和出图期间工程师仍可撤回确认或换图纸。
pub(crate) fn verify_snapshot(
    store: &Store,
    project: &str,
    sha256: &str,
    rows: &[BomLineReview],
) -> Result<(), Box<dyn Error>> {
    let current = store.bom_review_report(project)?;
    if current.step_sha256 != sha256 || current.rows != rows {
        return Err("出图期间图纸或复核结果变了，图片没有保存，请重新出图".into());
    }
    Ok(())
}
