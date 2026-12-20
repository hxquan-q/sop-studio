//! 校验物料行指认的 STEP 实例：路径规范、数量、BOM 候选与关联草稿范围，以及跨页唯一性。

use std::collections::HashSet;

use sop_ingest::MatchBasis;
use sop_model::{MaterialLine, MaterialProposal, MaterialRole, Page, Quantity};
use sop_store::{IngestRecord, Result, Store, StoreError};

use super::{archived_material, cad_choice::reliable, ingest, ranked_candidates};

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
    if matches!(&material.role, MaterialRole::Direct) {
        let record = ingest(store, project_id)?
            .ok_or_else(|| StoreError::Invalid("项目没有导入记录，不能指认 STEP 实例".into()))?;
        let proposals = store.material_proposals(project_id)?;
        check_candidates(&record, material, &proposals, &paths)?;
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
    proposals: &[MaterialProposal],
    paths: &[String],
) -> Result<()> {
    let Some(line) = archived_material(record, material) else {
        return Err(StoreError::Invalid(format!(
            "物料行 {} 对不上归档 BOM 行，不能指认 STEP 实例；先用 draft_operation 按 BOM 行重新分料",
            material.part_no
        )));
    };
    let strong = |candidate: &sop_ingest::MatchCandidate| {
        matches!(
            candidate.basis,
            MatchBasis::Drawing {
                needs_confirmation: false,
                ..
            } | MatchBasis::ControlledAlias { .. }
        )
    };
    let strong_paths = |own: bool| -> HashSet<String> {
        record
            .matches
            .lines
            .iter()
            .filter(|other| (other.row == line.row) == own)
            .flat_map(|other| &other.candidates)
            .filter(|candidate| strong(candidate))
            .filter_map(|candidate| {
                sop_render::canonical_occurrence_path(&candidate.occurrence_id).ok()
            })
            .collect()
    };
    // 本行自己也有完整图号或受控别名时不排除：同一零件分列在几行 BOM 时仍可各自指认。
    let own = strong_paths(true);
    let excluded: HashSet<String> = strong_paths(false)
        .into_iter()
        .filter(|path| !own.contains(path))
        .collect();
    let mut allowed: HashSet<String> = ranked_candidates(record, line.row)
        .into_iter()
        .filter(|(candidate, contested)| {
            reliable(candidate, *contested) || candidate.effective_body_count() > 0
        })
        .filter_map(|(candidate, _)| {
            sop_render::canonical_occurrence_path(&candidate.occurrence_id).ok()
        })
        .filter(|path| !excluded.contains(path))
        .collect();
    for draft in proposals.iter().filter(|draft| draft.bom_row == line.row) {
        allowed.extend(
            draft
                .occurrences
                .iter()
                .filter_map(|path| sop_render::canonical_occurrence_path(path).ok()),
        );
    }
    for path in paths {
        if !allowed.contains(path) {
            return Err(StoreError::Invalid(format!(
                "{path} 不是 BOM 第 {} 行的候选或关联草稿；未匹配的实例先用 propose_material 关联到该行",
                line.row
            )));
        }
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
    use sop_ingest::{BomLine, BomMatch, MatchCandidate, MatchReport};
    use sop_model::{Actor, DocumentInfo, PageHeader, Signoff, Source, SourceKind};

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

    fn candidate(
        occurrence: &str,
        basis: MatchBasis,
        body_count: usize,
        rank: u32,
    ) -> MatchCandidate {
        MatchCandidate {
            occurrence_id: occurrence.into(),
            path: vec![occurrence.into()],
            component: String::new(),
            body_count,
            subtree_body_count: body_count,
            basis,
            rank,
        }
    }

    fn partial(occurrence: &str) -> MatchCandidate {
        candidate(
            occurrence,
            MatchBasis::Drawing {
                drawing_no: "D-1".into(),
                needs_confirmation: true,
            },
            1,
            3,
        )
    }

    fn name_only(occurrence: &str) -> MatchCandidate {
        candidate(
            occurrence,
            MatchBasis::Name {
                name: "物料4".into(),
            },
            1,
            4,
        )
    }

    fn exact(occurrence: &str) -> MatchCandidate {
        candidate(
            occurrence,
            MatchBasis::Drawing {
                drawing_no: "D-1".into(),
                needs_confirmation: false,
            },
            1,
            1,
        )
    }

    fn record(row: u32, lines: Vec<(u32, Vec<MatchCandidate>)>) -> IngestRecord {
        IngestRecord {
            sources: Vec::new(),
            bom: vec![bom_line(row)],
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: MatchReport {
                lines: lines
                    .into_iter()
                    .map(|(row, candidates)| BomMatch { row, candidates })
                    .collect(),
                unmatched_occurrences: Vec::new(),
            },
            allocations: Vec::new(),
            findings: Vec::new(),
            bom_source: None,
            reference_assessment: None,
        }
    }

    fn proposal(row: u32, occurrences: &[&str]) -> MaterialProposal {
        MaterialProposal {
            id: "draft".into(),
            project_id: "p".into(),
            bom_row: row,
            bom_evidence_sha256: "bom".into(),
            step_sha256: "step".into(),
            occurrences: occurrences.iter().map(|p| (*p).to_owned()).collect(),
            reason: "形状一致".into(),
            actor: Actor::Studio,
            conversation_id: "c".into(),
            at: "t".into(),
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
    fn partial_drawing_and_name_only_candidates_are_allowed() {
        let record = record(4, vec![(4, vec![partial("1/2"), name_only("1/3")])]);
        let row = material(4, MaterialRole::Direct, Quantity::Count { value: 2 });
        assert!(check_candidates(&record, &row, &[], &["1/2".into(), "1/3".into()]).is_ok());
    }

    #[test]
    fn exact_drawing_candidate_on_another_row_is_rejected() -> Result<()> {
        let record = record(
            4,
            vec![(4, vec![name_only("2/1")]), (5, vec![exact("2/1")])],
        );
        let row = material(4, MaterialRole::Direct, Quantity::Count { value: 1 });
        let error = check_candidates(&record, &row, &[], &["2/1".into()])
            .err()
            .ok_or_else(|| StoreError::Invalid("应当被拒绝".into()))?;
        assert!(
            matches!(&error, StoreError::Invalid(message) if message.contains("不是 BOM 第 4 行")),
            "{error}"
        );
        let shared = self::record(4, vec![(4, vec![exact("2/1")]), (5, vec![exact("2/1")])]);
        assert!(check_candidates(&shared, &row, &[], &["2/1".into()]).is_ok());
        Ok(())
    }

    #[test]
    fn draft_proposal_instances_are_allowed() {
        let record = record(4, vec![(4, vec![name_only("1/2")])]);
        let row = material(4, MaterialRole::Direct, Quantity::Count { value: 1 });
        assert!(check_candidates(&record, &row, &[proposal(4, &["3/9"])], &["3/9".into()]).is_ok());
        assert!(
            check_candidates(&record, &row, &[proposal(5, &["3/9"])], &["3/9".into()]).is_err()
        );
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
        let record = record(4, vec![(4, vec![partial("1/2")])]);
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
    fn subassembly_candidate_with_subtree_bodies_is_allowed() {
        let mut sub = exact("1/4");
        sub.body_count = 0;
        sub.subtree_body_count = 3;
        let record = record(4, vec![(4, vec![sub])]);
        let row = material(4, MaterialRole::Direct, Quantity::Count { value: 1 });
        assert!(check_candidates(&record, &row, &[], &["1/4".into()]).is_ok());

        let empty = candidate(
            "1/5",
            MatchBasis::Drawing {
                drawing_no: "D-1".into(),
                needs_confirmation: false,
            },
            0,
            1,
        );
        let empty_record = self::record(4, vec![(4, vec![empty])]);
        assert!(check_candidates(&empty_record, &row, &[], &["1/5".into()]).is_err());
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
