//! 按位置找出和一件零件挨着的其他零件，用来在同款多件里选同一安装位。

use sop_render::{RenderError, Renderer};

use super::*;
use cad_preview::bom_views::{part_bounds, placed_bodies, volume};
use cad_preview::{Claims, within};

/// 包围盒相距不超过它（毫米）的算挨着。
const NEAR_MM: f64 = 1.0;
const LISTED: usize = 20;

/// 自身落在目标包围盒里的比例大的排在前面，比例相同时小件在前：穿在目标里的螺钉、垫片先列，大腔体在后。
pub(super) fn run(
    renderer: &mut Renderer,
    target: &str,
    claims: &Claims,
) -> Result<Value, RenderError> {
    let occurrences = cad_group::read_component_occurrences(renderer)?;
    let placed = placed_bodies(renderer, &occurrences)?;
    let parts = part_bounds(&placed);
    let own = parts
        .iter()
        .filter(|(path, _)| within(path, target))
        .map(|(_, bounds)| *bounds)
        .reduce(cad_group::union)
        .ok_or_else(|| RenderError::Invalid(format!("实例 {target} 没有实体")))?;
    let mut near: Vec<(f64, f64, &str)> = parts
        .iter()
        .filter(|(path, _)| !within(path, target))
        .filter(|(_, other)| {
            (0..3).all(|i| {
                other.min[i] <= own.max[i] + NEAR_MM && own.min[i] <= other.max[i] + NEAR_MM
            })
        })
        .map(|(path, other)| {
            let share: f64 = (0..3)
                .map(|i| {
                    let shared = other.max[i].min(own.max[i]) - other.min[i].max(own.min[i]);
                    shared.max(0.0) / (other.max[i] - other.min[i]).max(f64::EPSILON)
                })
                .product();
            // 取整后再比，大腔体沾上的一点重叠不能排到贴着的小件前面。
            ((share * 1000.0).round() / 1000.0, volume(other), *path)
        })
        .collect();
    near.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.total_cmp(&b.1)));
    let mut listed: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (share, _, path) in near {
        let rows = claims.rows_of(path);
        // BOM 行对到子装配时，写它认定的那个实例，不写里面的零件。
        let shown = rows.first().map_or(path, |(_, claimed)| *claimed);
        if within(target, shown) || !seen.insert(shown) {
            continue;
        }
        let component = occurrences
            .iter()
            .find(|o| o.occurrence_id == shown)
            .map(|o| o.component_name.as_str());
        listed.push(json!({
            "occurrence": shown,
            "component": component,
            "insideShare": share,
            "bomRows": rows.iter().filter(|(_, claimed)| *claimed == shown).map(|(row, _)| json!({
                "bomRow": row.bom_row, "name": row.name, "matchState": row.state,
            })).collect::<Vec<_>>(),
        }));
    }
    let total = listed.len();
    listed.truncate(LISTED);
    Ok(json!({"basis": "boundingBox", "total": total, "items": listed}))
}
