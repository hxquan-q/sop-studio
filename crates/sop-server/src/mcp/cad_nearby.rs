//! 按位置找出和一件零件挨着的其他零件，用来在同款多件里选同一安装位。

use std::collections::{BTreeMap, BTreeSet};

use sop_model::CadCandidateBounds;
use sop_render::{RenderError, Renderer};

use super::*;
use cad_preview::bom_views::{Placed, difference_text, part_bounds, placed_bodies, volume};
use cad_preview::{Claims, within};

/// 包围盒相距不超过它（毫米）的算挨着。
const NEAR_MM: f64 = 1.0;
const LISTED: usize = 20;
/// 腔体可能是许多待复核行的候选，每件只列前几行。
const ROWS: usize = 3;

/// 整机各零件的位置，读一次可以查多个实例。
pub(crate) struct Places {
    occurrences: Vec<sop_ingest::Occurrence>,
    placed: Placed,
}

impl Places {
    pub(crate) fn read(renderer: &mut Renderer) -> Result<Self, RenderError> {
        let occurrences = cad_group::read_component_occurrences(renderer)?;
        let placed = placed_bodies(renderer, &occurrences)?;
        Ok(Self {
            occurrences,
            placed,
        })
    }

    pub(crate) fn component(&self, path: &str) -> Option<&str> {
        (self.occurrences.iter())
            .find(|o| o.occurrence_id == path)
            .map(|o| o.component_name.as_str())
    }

    /// `bounds` 是 `target` 自己的包围盒，`bomRows` 是认定它或把它当候选的行（没有时按最近的上级
    /// `bomRowsFrom` 算），`items` 是挨着它的实例。
    pub(crate) fn near(&self, target: &str, claims: &Claims) -> Result<Value, RenderError> {
        let parts = part_bounds(&self.placed);
        let own = bounds_of(&parts, target).ok_or_else(|| {
            RenderError::Invalid(format!("归档 STEP 中没有实例 {target}，或它没有实体"))
        })?;
        let near = touching(&parts, target, &own, |path| {
            claims
                .rows_of(path)
                .into_iter()
                .map(|(_, own)| own)
                .collect()
        });
        let items: Vec<Value> = (near.iter().take(LISTED))
            .map(|(path, share, bounds)| {
                let mut rows: Vec<_> = (claims.rows_of(path).into_iter())
                    .filter(|(_, own)| own == path)
                    .map(|(row, _)| row)
                    .collect();
                rows.sort_by_key(|row| !row.state.is_settled());
                json!({
                    "occurrence": path,
                    "component": self.component(path),
                    "insideShare": share,
                    "bounds": bounds,
                    "bomRowCount": rows.len(),
                    "bomRows": rows.iter().take(ROWS).map(|row| json!({
                        "bomRow": row.bom_row, "name": row.name, "matchState": row.state,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let mut found = json!({
            "basis": "boundingBox", "bounds": own, "total": near.len(), "items": items,
        });
        if let Some((from, rows)) = owners(claims, target) {
            found["bomRowCount"] = json!(rows.len());
            found["bomRows"] = (rows.iter().take(ROWS))
                .map(|row| {
                    let mut out = json!({
                        "bomRow": row.bom_row, "name": row.name, "matchState": row.state,
                    });
                    if !row.differences.is_empty() {
                        out["differences"] = json!(difference_text(row));
                    }
                    out
                })
                .collect();
            if from != target {
                found["bomRowsFrom"] = json!(from);
            }
        }
        Ok(found)
    }
}

/// 最近一级认领 `target` 的实例和那些行，对上的行在前。
fn owners<'a>(claims: &'a Claims, target: &str) -> Option<(&'a str, Vec<&'a BomLineReview>)> {
    let claimed = claims.rows_of(target);
    let from = claimed
        .iter()
        .map(|(_, own)| *own)
        .max_by_key(|own| own.len())?;
    let mut rows: Vec<_> = (claimed.into_iter())
        .filter(|(_, own)| *own == from)
        .map(|(row, _)| row)
        .collect();
    rows.sort_by_key(|row| !row.state.is_settled());
    Some((from, rows))
}

fn bounds_of(parts: &BTreeMap<&str, CadCandidateBounds>, root: &str) -> Option<CadCandidateBounds> {
    (parts.iter())
        .filter(|(path, _)| within(path, root))
        .map(|(_, bounds)| *bounds)
        .reduce(cad_group::union)
}

/// 和 `target` 挨着的实例，以及自身落在它包围盒里的比例。比例大的在前，相同时小件在前：
/// 穿在目标里的螺钉、垫片先列，大腔体在后。
///
/// 零件归到最近一级有 BOM 行认定的实例（`claimed` 给出包含该零件的这些实例）；
/// 那一级也包含目标时，它不是邻件，列零件本身。
fn touching<'a>(
    parts: &BTreeMap<&'a str, CadCandidateBounds>,
    target: &str,
    own: &CadCandidateBounds,
    claimed: impl Fn(&str) -> Vec<&'a str>,
) -> Vec<(&'a str, f64, CadCandidateBounds)> {
    let shown: BTreeSet<&str> = (parts.iter())
        .filter(|(path, _)| !within(path, target))
        .filter(|(_, other)| {
            (0..3).all(|i| {
                other.min[i] <= own.max[i] + NEAR_MM && own.min[i] <= other.max[i] + NEAR_MM
            })
        })
        .map(|(path, _)| {
            (claimed(path).into_iter())
                .filter(|root| !within(target, root))
                .max_by_key(|root| root.len())
                .unwrap_or(path)
        })
        .collect();
    let mut near: Vec<(&str, f64, CadCandidateBounds)> = (shown.into_iter())
        .filter_map(|path| Some((path, bounds_of(parts, path)?)))
        .map(|(path, other)| {
            let share: f64 = (0..3)
                .map(|i| {
                    let shared = other.max[i].min(own.max[i]) - other.min[i].max(own.min[i]);
                    shared.max(0.0) / (other.max[i] - other.min[i]).max(f64::EPSILON)
                })
                .product();
            // 取整后再比，大腔体沾上的一点重叠不能排到贴着的小件前面。
            (path, (share * 1000.0).round() / 1000.0, other)
        })
        .collect();
    near.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then(volume(&a.2).total_cmp(&volume(&b.2)))
    });
    near
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_model::BomMatchState::{Matched, NeedsReview};

    #[test]
    fn a_part_belongs_to_the_rows_of_its_nearest_claimed_level() {
        let rows = [
            cad_choice::judged(10, Matched, &["2"]),
            cad_choice::judged(11, NeedsReview, &["2/5"]),
            cad_choice::judged(12, Matched, &["2/5"]),
        ];
        let claims = Claims::from_rows(
            &rows,
            sop_ingest::MatchReport {
                lines: Vec::new(),
                unmatched_occurrences: Vec::new(),
                absorbed: Vec::new(),
            },
        );
        let owned = |path: &str| {
            owners(&claims, path)
                .map(|(from, rows)| (from, rows.iter().map(|r| r.bom_row).collect::<Vec<_>>()))
        };
        assert_eq!(owned("2/5/1"), Some(("2/5", vec![12, 11])));
        assert_eq!(owned("2/4"), Some(("2", vec![10])));
        assert_eq!(owned("3"), None);
    }

    #[test]
    fn neighbours_belong_to_the_nearest_claimed_level() {
        let cube = |x: f64, size: f64| CadCandidateBounds {
            min: [x, 0.0, 0.0],
            max: [x + size, size, size],
        };
        // 组件 2 里有支架 2/4、穿在支架里的螺钉 2/5 和没有 BOM 行的 2/6；3 是只有上级有 BOM 行的外购件。
        let parts = BTreeMap::from([
            ("1", cube(0.0, 100.0)),
            ("2/4", cube(10.0, 10.0)),
            ("2/5", cube(12.0, 2.0)),
            ("2/6", cube(20.0, 5.0)),
            ("3/1", cube(18.0, 1.0)),
            ("3/2", cube(19.0, 20.0)),
        ]);
        let claimed = |path: &str| -> Vec<&'static str> {
            (["1", "2", "2/4", "2/5", "3"].into_iter())
                .filter(|root| within(path, root))
                .collect()
        };
        let near = |target: &str| -> Vec<(&str, f64)> {
            let Some(own) = bounds_of(&parts, target) else {
                return Vec::new();
            };
            (touching(&parts, target, &own, claimed).into_iter())
                .map(|(path, share, _)| (path, share))
                .collect()
        };
        // 上级 2 也有 BOM 行，不能因此丢掉同组件里的支架。
        assert_eq!(near("2/5"), [("2/4", 0.008), ("1", 0.0)]);
        // 外购件按整体算比例，里面的小件整个落在支架里也不排到螺钉前面。
        let bracket = near("2/4");
        assert_eq!(bracket[0], ("2/5", 1.0));
        assert_eq!(
            bracket.iter().map(|(path, _)| *path).collect::<Vec<_>>(),
            ["2/5", "3", "1", "2/6"]
        );
        // 从组件外面查，里面的零件各列各的，没有自己 BOM 行的归到组件。
        let outside: Vec<&str> = near("3").into_iter().map(|(path, _)| path).collect();
        assert!(
            outside.contains(&"2/4") && outside.contains(&"2"),
            "{outside:?}"
        );
        assert!(bounds_of(&parts, "9").is_none());
    }
}
