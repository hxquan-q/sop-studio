//! 校验物料行指认的 STEP 实例：路径规范、数量、BOM 行是否对上，以及跨页唯一性。

use sop_ingest::unsettled_claim;
use sop_model::{BomLineReview, MaterialLine, MaterialRole, Page, Quantity};
use sop_store::{IngestRecord, Result, Store, StoreError};

use super::{bom_rows, cad_choice, ingest};

/// `pages` 是本次写入的工作副本：调用方每规范一格就把结果写回副本，
/// 同一次调用里后面的格据此查重。
pub(super) fn normalize(
    store: &Store,
    project_id: &str,
    pages: &[Page],
    page_id: &str,
    part_no: &str,
    value: &str,
) -> Result<String> {
    let page = pages
        .iter()
        .find(|p| p.id == page_id)
        .ok_or_else(|| StoreError::NotFound(format!("工序页 {page_id}")))?;
    let material = page
        .materials
        .iter()
        .find(|m| m.part_no == part_no)
        .ok_or_else(|| StoreError::NotFound(format!("物料行 {part_no}")))?;
    if value.trim().is_empty() {
        return Ok(value.to_owned());
    }
    let paths = parse_paths(value)?;
    if paths.is_empty() {
        return Ok(String::new());
    }
    check_quantity(material, &paths)?;
    match store.step_source(project_id) {
        Ok(_) => {}
        Err(StoreError::NotFound(_)) => {
            return Err(StoreError::Invalid(
                "项目没有 STEP 原件，不能指认 STEP 实例".into(),
            ));
        }
        Err(e) => return Err(e),
    }
    let record = ingest(store, project_id)?
        .ok_or_else(|| StoreError::Invalid("项目没有导入记录，不能指认 STEP 实例".into()))?;
    let rows = bom_rows(store, project_id)?;
    if matches!(&material.role, MaterialRole::Direct) {
        check_candidates(&record, material, &rows, &paths)?;
    } else if let Some(row) = paths
        .iter()
        .find_map(|path| unsettled_claim(&rows, &record.matches, path, &[]))
    {
        return Err(cad_choice::unsettled(row, "指认"));
    }
    check_unique(pages, page_id, part_no, &paths)?;
    Ok(paths.join("\n"))
}

fn paths_overlap(a: &str, b: &str) -> bool {
    a == b
        || a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'))
        || b.strip_prefix(a).is_some_and(|rest| rest.starts_with('/'))
}

fn parse_paths(value: &str) -> Result<Vec<String>> {
    let mut paths: Vec<String> = Vec::new();
    for (index, raw) in value
        .split(|c: char| c.is_whitespace() || matches!(c, '、' | ',' | '，'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .enumerate()
    {
        let path = sop_render::canonical_occurrence_path(raw).map_err(|_| {
            StoreError::Invalid(format!(
                "第 {} 段「{raw}」不是有效的 STEP 实例路径",
                index + 1
            ))
        })?;
        if let Some(existing) = paths.iter().find(|existing| paths_overlap(existing, &path)) {
            return Err(StoreError::Invalid(format!(
                "第 {} 段「{raw}」与前面的实例路径重复或存在父子包含：{existing}",
                index + 1
            )));
        }
        paths.push(path);
    }
    Ok(paths)
}

fn check_quantity(material: &MaterialLine, paths: &[String]) -> Result<()> {
    let Quantity::Count { value } = material.qty_page else {
        return Err(StoreError::Invalid(format!(
            "本工序用量为{}，不是按件计数；给出的 STEP 实例数为 {}",
            quantity_text(&material.qty_page),
            paths.len()
        )));
    };
    if usize::try_from(value).ok() != Some(paths.len()) {
        return Err(StoreError::Invalid(format!(
            "本工序用量为 {value} 件，给出的 STEP 实例数为 {}，两者须相等",
            paths.len()
        )));
    }
    Ok(())
}

fn quantity_text(quantity: &Quantity) -> String {
    match quantity {
        Quantity::Count { value } => format!(" {value} 件"),
        Quantity::Measured { value, unit } => format!(" {value} {unit}"),
        Quantity::AsNeeded => "适量".into(),
    }
}

fn check_candidates(
    record: &IngestRecord,
    material: &MaterialLine,
    rows: &[BomLineReview],
    paths: &[String],
) -> Result<()> {
    let Some(line) = record.material_line(material) else {
        return Err(StoreError::Invalid(format!(
            "物料行 {} 对不上归档 BOM 行，不能指认 STEP 实例；先用 draft_operation 按 BOM 行重新分料",
            material.part_no
        )));
    };
    if let Some(row) = rows
        .iter()
        .find(|row| row.bom_row == line.row && !row.state.is_settled())
    {
        return Err(cad_choice::unsettled(row, "指认"));
    }
    let settled = cad_choice::settled(rows, line.row);
    if let Some(path) = paths.iter().find(|path| !settled.contains(path)) {
        return Err(StoreError::Invalid(format!(
            "{path} 不是 BOM 第 {} 行认定的 STEP 实例",
            line.row
        )));
    }
    Ok(())
}

fn check_unique(pages: &[Page], page_id: &str, part_no: &str, paths: &[String]) -> Result<()> {
    for other_page in pages {
        for material in &other_page.materials {
            if other_page.id == page_id && material.part_no == part_no {
                continue;
            }
            for existing in &material.occurrences {
                let Ok(existing) = sop_render::canonical_occurrence_path(existing) else {
                    continue;
                };
                if let Some(conflict) = paths.iter().find(|path| paths_overlap(path, &existing)) {
                    if conflict == &existing {
                        return Err(StoreError::Conflict(format!(
                            "{existing} 已指认给 {} 的 {}",
                            other_page.operation_id, material.name
                        )));
                    }
                    return Err(StoreError::Conflict(format!(
                        "{conflict} 与已指认给 {} 的 {}（{existing}）存在父子包含冲突",
                        other_page.operation_id, material.name
                    )));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::mcp::cad_choice::judged;
    use sop_ingest::{BomLine, MatchReport};
    use sop_model::{
        BomDifference, BomDifferenceField, BomMatchState, DocumentInfo, PageHeader, Signoff,
        Source, SourceKind,
    };

    fn bom_line(row: u32) -> BomLine {
        BomLine {
            row,
            sequence: row.to_string(),
            parent_sequence: None,
            part_no: format!("P{row}"),
            drawing_no: None,
            name: format!("物料{row}"),
            specification: None,
            quantity: Some(Quantity::Count { value: 1 }),
            unit: "件".into(),
            position: None,
            key_material: false,
            qty_product: None,
            remark: None,
            source: Source {
                kind: SourceKind::Bom,
                reference: format!("第 {row} 行"),
                note: None,
            },
        }
    }

    fn material(row: u32, role: MaterialRole, qty_page: Quantity) -> MaterialLine {
        MaterialLine {
            seq: 1,
            part_no: format!("P{row}"),
            name: format!("物料{row}"),
            role,
            qty_page,
            qty_product: None,
            occurrences: Vec::new(),
            sources: vec![bom_line(row).source],
        }
    }

    fn record(row: u32) -> IngestRecord {
        IngestRecord {
            sources: Vec::new(),
            bom: vec![bom_line(row)],
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: MatchReport {
                lines: Vec::new(),
                unmatched_occurrences: Vec::new(),
                absorbed: Vec::new(),
            },
            allocations: Vec::new(),
            findings: Vec::new(),
            bom_source: None,
            reference_assessment: None,
        }
    }

    fn page(id: &str, operation_id: &str, materials: Vec<MaterialLine>) -> Page {
        Page {
            id: id.into(),
            operation_id: operation_id.into(),
            sheet_name: operation_id.into(),
            layout_id: "layout".into(),
            header: PageHeader {
                product: String::new(),
                operation_code: operation_id.into(),
                operation_name: String::new(),
                hsf: false,
                esd: false,
                key_station: false,
            },
            materials,
            standard: None,
            steps: Vec::new(),
            mutual_check: Vec::new(),
            self_check: Vec::new(),
            notes: Vec::new(),
            technical_requirements: Vec::new(),
            parameters: Vec::new(),
            tools: Vec::new(),
            panels: Vec::new(),
            callouts: Vec::new(),
            overview: None,
            continuation: None,
            overrides: Vec::new(),
            document: DocumentInfo {
                number: String::new(),
                template_no: String::new(),
                page: 1,
                pages: 1,
            },
            signoff: Signoff::default(),
            history: Vec::new(),
        }
    }

    #[test]
    fn only_instances_of_a_settled_row_can_be_designated() -> Result<()> {
        let record = record(4);
        let row = material(4, MaterialRole::Direct, Quantity::Count { value: 1 });
        let check = |rows: &[BomLineReview], path: &str| {
            check_candidates(&record, &row, rows, &[path.to_owned()])
        };
        for state in [BomMatchState::Matched, BomMatchState::Confirmed] {
            let rows = [
                judged(4, state, &["1/2", "1/3"]),
                judged(5, BomMatchState::Matched, &["2/1"]),
            ];
            assert!(check(&rows, "1/3").is_ok());
            assert!(check(&rows, "2/1").is_err());
        }
        let mut waiting = judged(4, BomMatchState::NeedsReview, &["1/2"]);
        waiting.differences = vec![BomDifference {
            field: BomDifferenceField::Revision,
            bom: Some("A".into()),
            model: Some("D".into()),
        }];
        let error = check(&[waiting], "1/2")
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?
            .to_string();
        assert!(error.contains("版次 BOM A，图纸 D"), "{error}");
        assert!(check(&[judged(4, BomMatchState::NotFound, &[])], "1/2").is_err());
        Ok(())
    }

    #[test]
    fn quantity_must_be_count_matching_instances() -> Result<()> {
        let two = material(4, MaterialRole::Direct, Quantity::Count { value: 2 });
        let error = check_quantity(&two, &["1/2".into()])
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(
            matches!(&error, StoreError::Invalid(message) if message.contains("2 件") && message.contains("实例数为 1")),
            "{error}"
        );
        let measured = material(
            4,
            MaterialRole::Direct,
            Quantity::Measured {
                value: 0.5,
                unit: "g".into(),
            },
        );
        let error = check_quantity(&measured, &["1/2".into()])
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(
            matches!(&error, StoreError::Invalid(message) if message.contains("不是按件计数") && message.contains(" 1")),
            "{error}"
        );
        let one = material(4, MaterialRole::Direct, Quantity::Count { value: 1 });
        assert!(check_quantity(&one, &["1/2".into()]).is_ok());
        Ok(())
    }

    #[test]
    fn restated_rows_still_check_quantity_and_direct_rows_need_a_bom_line() -> Result<()> {
        let restated = material(
            4,
            MaterialRole::Restated {
                from_operation: "OP1".into(),
            },
            Quantity::Count { value: 2 },
        );
        assert!(check_quantity(&restated, &["1/2".into()]).is_err());
        let record = record(4);
        let mut orphan = material(9, MaterialRole::Direct, Quantity::Count { value: 1 });
        orphan.sources.clear();
        let error = check_candidates(&record, &orphan, &[], &["1/2".into()])
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(error.to_string().contains("对不上归档 BOM 行"), "{error}");
        Ok(())
    }

    #[test]
    fn duplicate_and_invalid_paths_are_rejected() -> Result<()> {
        let error = parse_paths("1/2\n1/2")
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(
            matches!(&error, StoreError::Invalid(message) if message.contains("第 2 段") && message.contains("重复")),
            "{error}"
        );
        let error = parse_paths("1/02, 1/2")
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(
            matches!(&error, StoreError::Invalid(message) if message.contains("第 2 段") && message.contains("重复")),
            "{error}"
        );
        let error = parse_paths("1/2\nA/b")
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(
            matches!(&error, StoreError::Invalid(message) if message.contains("第 2 段") && message.contains("A/b")),
            "{error}"
        );
        assert_eq!(
            parse_paths(" 01/02 、 3 , 4，5 ")?,
            vec!["1/2", "3", "4", "5"]
        );
        Ok(())
    }

    #[test]
    fn cross_page_and_same_page_other_row_conflicts_are_rejected() -> Result<()> {
        let mut own = material(4, MaterialRole::Direct, Quantity::Count { value: 1 });
        own.occurrences = vec!["1/2".into()];
        let mut same_page_other = material(5, MaterialRole::Direct, Quantity::Count { value: 1 });
        same_page_other.occurrences = vec!["3/4".into()];
        let mut other_page = material(6, MaterialRole::Direct, Quantity::Count { value: 1 });
        other_page.occurrences = vec!["2/3".into()];
        let pages = vec![
            page("p1", "OP1", vec![own, same_page_other]),
            page("p2", "OP2", vec![other_page]),
        ];
        assert!(check_unique(&pages, "p1", "P4", &["1/2".into()]).is_ok());
        let error = check_unique(&pages, "p1", "P4", &["3/4".into()])
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(
            matches!(&error, StoreError::Conflict(message) if message == "3/4 已指认给 OP1 的 物料5"),
            "{error}"
        );
        let error = check_unique(&pages, "p1", "P4", &["2/3".into()])
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(
            matches!(&error, StoreError::Conflict(message) if message == "2/3 已指认给 OP2 的 物料6"),
            "{error}"
        );
        // 祖先与后代路径互斥：子装配已指认其子件时，父路径被拒绝；反之亦然。
        assert!(matches!(
            check_unique(&pages, "p1", "P4", &["2".into()]),
            Err(StoreError::Conflict(_))
        ));
        assert!(matches!(
            check_unique(&pages, "p1", "P4", &["2/3/9".into()]),
            Err(StoreError::Conflict(_))
        ));
        assert!(parse_paths("1/2\n1/2/3").is_err());
        Ok(())
    }

    #[test]
    fn empty_value_passes_and_missing_row_is_not_found() -> Result<()> {
        let root = tempfile::tempdir().map_err(|e| StoreError::Io {
            path: "temp".into(),
            source: e,
        })?;
        let store = Store::open(root.path().join("studio"))?;
        let row = material(4, MaterialRole::Direct, Quantity::Count { value: 1 });
        let pages = [page("p1", "OP1", vec![row])];
        assert_eq!(normalize(&store, "p1", &pages, "p1", "P4", "")?, "");
        assert!(matches!(
            normalize(&store, "p1", &pages, "p1", "P9", ""),
            Err(StoreError::NotFound(_))
        ));
        Ok(())
    }

    #[test]
    fn missing_ingest_or_step_is_invalid() -> Result<()> {
        let root = tempfile::tempdir().map_err(|e| StoreError::Io {
            path: "temp".into(),
            source: e,
        })?;
        let mut store = Store::open(root.path().join("studio"))?;
        let project = store.open_folder(&root.path().join("input").to_string_lossy())?;
        let id = project.id.clone();
        let row = material(4, MaterialRole::Direct, Quantity::Count { value: 1 });
        let pages = [page("p1", "OP1", vec![row])];
        let error = normalize(&store, &id, &pages, "p1", "P4", "1/2")
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(error.to_string().contains("STEP"), "{error}");
        let dir = store.project_dir(&id)?;
        let io = |e| StoreError::Io {
            path: "ingest.json".into(),
            source: e,
        };
        fs::create_dir_all(&dir).map_err(io)?;
        fs::write(
            dir.join("ingest.json"),
            br#"{"geometry":{"kind":"step","index":0},"sources":[],"bom":[],"matches":{"lines":[],"unmatchedOccurrences":[]},"allocations":[],"findings":[]}"#,
        )
        .map_err(io)?;
        let error = normalize(&store, &id, &pages, "p1", "P4", "1/2")
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(error.to_string().contains("STEP"), "{error}");
        Ok(())
    }
}
