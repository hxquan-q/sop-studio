use sop_model::{Source, SourceKind};

use super::*;

fn line(row: u32, name: &str, spec: Option<&str>) -> BomLine {
    BomLine {
        row,
        sequence: row.to_string(),
        parent_sequence: None,
        part_no: format!("PART{row}"),
        drawing_no: None,
        name: name.into(),
        specification: spec.map(String::from),
        quantity: None,
        unit: "PC".into(),
        position: None,
        key_material: false,
        qty_product: Some(Quantity::Count { value: 1 }),
        remark: None,
        source: Source {
            kind: SourceKind::Bom,
            reference: format!("第{row}行"),
            note: None,
        },
    }
}

fn occurrence(id: &str, component: &str, placement: &str) -> Occurrence {
    Occurrence {
        occurrence_id: id.into(),
        path: vec!["装配体".into(), placement.into()],
        component_name: component.into(),
        bodies: vec!["实体".into()],
        subtree_body_count: 1,
    }
}

#[test]
fn equivalent_descriptions_stay_weak_and_show_only_the_matched_text() {
    let bom = [
        line(2, "内六角螺钉", Some("M6×20")),
        line(3, "内六角螺钉 M6×20", None),
    ];
    let parts = [occurrence("1", "内六角螺钉", "内六角螺钉_M６x２０:1")];
    let (report, findings) = match_bom(&bom, &parts, &[]);
    for (entry, text) in report
        .lines
        .iter()
        .zip(["内六角螺钉\\M6×20", "内六角螺钉 M6×20"])
    {
        assert_eq!(entry.candidates.len(), 1);
        let candidate = &entry.candidates[0];
        assert_eq!(candidate.rank, 4);
        assert!(matches!(&candidate.basis, MatchBasis::Name { name } if name == text));
        for code in ["name-only", "ambiguous", "count"] {
            assert!(findings.iter().any(|f| {
                f.id == format!("bom:{}:{code}", entry.row)
                    && (code != "count" || f.actual.as_deref() == Some("0"))
            }));
        }
    }
}

#[test]
fn bare_label_does_not_mask_a_different_dimension() {
    for (spec, other) in [
        ("M6", "M60"),
        ("M6×20", "M6x200"),
        ("M6×200", "M6x20"),
        ("M2.5×10", "M25x10"),
        ("M2.5×10", "M2.51x10"),
        ("M6×2.05", "M6x20.5"),
        ("6.5×12", "65x12"),
        ("1.5", "2.5"),
    ] {
        let bom = [
            line(2, "螺钉", Some(spec)),
            line(3, &format!("螺钉 {spec}"), None),
        ];
        let label = format!("螺钉 ({other}):1");
        let mut body = occurrence("3", "螺钉", "螺钉:3");
        body.bodies = vec![format!("螺钉_{other}")];
        let parts = [
            occurrence("1", "螺钉", &label),
            occurrence("2", &label, "螺钉:2"),
            body,
            occurrence("4", "螺钉", other),
        ];
        let (report, _) = match_bom(&bom, &parts, &[]);
        for entry in &report.lines {
            assert!(entry.candidates.is_empty(), "{spec} / {other}");
        }
        assert_eq!(report.unmatched_occurrences, parts);
    }
}

#[test]
fn weak_matches_require_a_local_name_and_preserve_decimal_boundaries() {
    let bom = [line(2, "垫片", Some("6.5×12"))];
    let mut body = occurrence("2", "零件", "零件:1");
    body.bodies = vec!["垫片（６．５＊１２）".into()];
    let mut parent = occurrence("4", "零件", "6.5x12:1");
    parent.path[0] = "垫片，6.5x12".into();
    let parts = [
        body,
        occurrence("1", "垫片", "垫片：１"),
        occurrence("3", "零件", "垫片，６．５ × １２：２"),
        parent,
        occurrence("5", "垫片 65x12", "垫片 6-5x12"),
    ];
    let (report, _) = match_bom(&bom, &parts, &[]);
    let names: Vec<_> = report.lines[0]
        .candidates
        .iter()
        .filter_map(|c| match &c.basis {
            MatchBasis::Name { name } => Some((c.occurrence_id.as_str(), name.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        names,
        [("1", "垫片"), ("2", "垫片\\6.5×12"), ("3", "垫片\\6.5×12")]
    );
    assert_eq!(report.unmatched_occurrences, parts[3..]);
}

#[test]
fn specification_alone_is_not_a_name() {
    let bom = [line(2, "", Some("M6×20")), line(3, "螺钉", Some("M6×20"))];
    let parts = [occurrence("1", "M6×20", "M６x２０:1")];
    let (report, _) = match_bom(&bom, &parts, &[]);
    assert_eq!(report.unmatched_occurrences, parts);
}

#[test]
fn name_normalization_neither_overrides_nor_creates_strong_evidence() {
    let mut row = line(2, "螺钉", Some("M6×20"));
    row.drawing_no = Some("PRT.7321-A".into());
    let aliases = [Alias {
        from: "螺钉M6×20".into(),
        to: row.part_no.clone(),
        source: Source {
            kind: SourceKind::CompanyStandard,
            reference: "别名登记第1条".into(),
            note: None,
        },
    }];
    let parts = [
        occurrence("1", "螺钉", "螺钉_M６x２０:1"),
        occurrence("2", "PRT7321", "螺钉_M6x20:2"),
        occurrence("3", "螺钉M6×20", "螺钉_M8x20:3"),
        occurrence("4", "PRT7321-A_V2", "螺钉M6×20:4"),
    ];
    let (report, findings) = match_bom(&[row], &parts, &aliases);
    let ranks: Vec<_> = report.lines[0]
        .candidates
        .iter()
        .map(|c| (c.occurrence_id.as_str(), c.rank))
        .collect();
    assert_eq!(ranks, [("4", 1), ("3", 2), ("2", 3), ("1", 4)]);
    assert!(findings.iter().any(|f| f.id == "bom:2:drawing-variant"));
    assert!(
        findings
            .iter()
            .any(|f| f.id == "bom:2:count" && f.actual.as_deref() == Some("2"))
    );
}
