//! 查实例旁边是哪些零件、属于哪几行 BOM，供命令行给同款多件选同一安装位。不出图，也不改项目。

use std::error::Error;
use std::path::Path;

use serde_json::{Value, json};
use sop_render::canonical_occurrence_path;
use sop_store::Store;

use crate::bom_figures::verify_snapshot;
use crate::mcp::cad_choice;
use crate::mcp::cad_nearby::Places;
use crate::mcp::cad_preview::Claims;
use crate::renders;

pub enum NearTarget {
    /// 这一行认定的每一件。没对上的行没有认定的实例，直接报差异。
    Row(u32),
    /// 完整实例路径。
    Occurrences(Vec<String>),
}

pub fn list_bom_neighbours(
    store: &Store,
    solidcraft: &Path,
    project: &str,
    target: NearTarget,
    stage: &dyn Fn(&str),
) -> Result<Value, Box<dyn Error>> {
    let report = store.bom_review_report(project)?;
    let paths: Vec<String> = match target {
        NearTarget::Row(n) => {
            let row = (report.rows.iter())
                .find(|row| row.bom_row == n)
                .ok_or_else(|| format!("归档 BOM 中没有第 {n} 行"))?;
            if !row.state.is_settled() {
                return Err(cad_choice::unsettled(row, "查安装位置").into());
            }
            row.occurrences().map(str::to_owned).collect()
        }
        NearTarget::Occurrences(paths) => paths
            .iter()
            .map(|path| canonical_occurrence_path(path))
            .collect::<Result<_, _>>()?,
    };
    let (step, _) = store.step_source(project)?;
    let claims = Claims::load(store, project)?;
    let mut slot = None;
    let open = renders::acquire(
        &mut slot,
        solidcraft,
        &step,
        &report.step_sha256,
        &renders::work_dir(store),
        stage,
        &|| None,
    )
    .map_err(|e| e.to_string())?;
    stage("读取零件位置");
    let places = Places::read(&mut open.renderer)?;
    let targets = paths
        .iter()
        .map(|path| {
            let mut near = places.near(path, &claims)?;
            near["occurrence"] = json!(path);
            near["component"] = json!(places.component(path));
            Ok(near)
        })
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    verify_snapshot(store, project, &report.step_sha256, &report.rows)
        .map_err(|_| "查询期间图纸或复核结果变了，请重新查询")?;
    Ok(json!({
        "projectId": project,
        "stepSha256": report.step_sha256,
        "units": "mm",
        "coordinateFrame": "world",
        "targets": targets,
    }))
}
