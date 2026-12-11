//! 链路检查：导入项目带件数型 BOM，按配方分料并生成修订后，复审给出跨工序用量对账发现。
//!
//! 运行：`cargo test -p sop-store --test allocation`

#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里这里只用到版式和模板")]
mod support;

use std::error::Error;
use std::fs;

use serde_json::json;
use sop_ingest::{
    BomLine, BomMatch, BomSheet, MatchBasis, MatchCandidate, MatchReport, ProductDraft,
};
use sop_model::{
    Actor, ChatMode, CompanyLibrary, FlowStep, ModelRef, OperationKind, Panel, Project, Quantity,
    Rect, Severity, SignGate, Source, SourceKind, TaskState, UserMessage, Verdict,
};
use sop_store::{NewTask, RecipeMaterial, RecipeUpdate, SourceFile, Store, TaskChange};
use support::{layout, template};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

const ID: &str = "allocation";

fn store() -> Result<(TempDir, Store), Box<dyn Error>> {
    let dir = TempDir::new()?;
    let store = Store::open(dir.path().join("data"))?;
    let layout = layout()?;
    let mut library: CompanyLibrary = serde_json::from_value(json!({
        "layouts": [], "standards": [], "tools": [], "stepPhrases": [],
        "standardParts": [], "consumables": []
    }))?;
    library.layouts.push(layout.clone());
    store.put_library(&library)?;
    let templates = store.root().join("library").join("templates");
    fs::create_dir_all(&templates)?;
    fs::write(
        templates.join("test.xlsx"),
        template(&layout)?.to_package("模板", &layout)?.to_bytes()?,
    )?;
    Ok((dir, store))
}

fn bom_line(row: u32, part_no: &str, count: u32) -> BomLine {
    let qty = Some(Quantity::Count { value: count });
    BomLine {
        row,
        sequence: row.to_string(),
        parent_sequence: None,
        part_no: part_no.into(),
        drawing_no: None,
        name: "支架".into(),
        specification: None,
        quantity: qty.clone(),
        unit: "PC".into(),
        position: None,
        key_material: false,
        qty_product: qty,
        remark: None,
        source: Source {
            kind: SourceKind::Bom,
            reference: format!("第{row}行"),
            note: None,
        },
    }
}

#[test]
fn ingested_bom_is_reconciled_when_a_revision_is_audited() -> TestResult {
    let (_dir, mut store) = store()?;
    let project: Project = serde_json::from_value(json!({
        "id": ID, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [{"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
                   "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}],
        "book": [], "views": [], "datums": [], "substitutions": []
    }))?;
    let line = bom_line(2, "PART-1", 2);
    let bom_source = line.source.clone();
    store.create_project(
        ProductDraft {
            project,
            bom: vec![line],
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: MatchReport {
                lines: Vec::new(),
                unmatched_occurrences: Vec::new(),
            },
            allocations: Vec::new(),
            findings: Vec::new(),
        },
        &[],
        None,
        None,
    )?;
    store.save_recipe(
        ID,
        "OP2",
        RecipeUpdate {
            by: "工程师".into(),
            base_version: None,
            basis: "按工艺要求裁定".into(),
            kind: OperationKind::Assembly,
            hsf: false,
            esd: false,
            no_new_material: false,
            steps: vec!["装入支架".into()],
            materials: vec![RecipeMaterial::Bom {
                bom_row: 2,
                sheet: None,
                name: None,
                quantity: Quantity::Count { value: 1 },
                basis: Source {
                    kind: SourceKind::Engineer,
                    reference: "工艺卡".into(),
                    note: None,
                },
            }],
            parameters: Vec::new(),
        },
    )?;

    let rev = store.generate(ID)?;
    let review = store.review(ID)?;
    let audit = review
        .audits
        .iter()
        .find(|a| a.revision == rev.number)
        .ok_or("没有复审")?;
    let f = audit
        .findings
        .iter()
        .find(|f| f.id == "bom:2:allocation")
        .ok_or_else(|| format!("没有对账发现：{:#?}", audit.findings))?;
    assert_eq!(
        (f.severity, f.expected.as_deref(), f.actual.as_deref()),
        (Severity::Review, Some("2"), Some("1"))
    );
    assert!(f.sources.contains(&bom_source), "{:#?}", f.sources);
    assert_eq!(audit.verdict, Verdict::NeedsReview, "{:#?}", audit.findings);
    assert_eq!(
        store.gate(ID, rev.number)?.gate,
        SignGate::NeedsConfirmation
    );
    Ok(())
}

/// 分料超过整机用量时，拒绝原因写出已分到哪些工序，Agent 能据此改成引用前道组件。
#[test]
fn over_allocation_names_the_operations_holding_the_quantity() -> TestResult {
    let (_dir, mut store) = store()?;
    let project: Project = serde_json::from_value(json!({
        "id": ID, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [
            {"id": "OP1", "code": "OP1", "name": "预制支架", "kind": "prefabrication",
             "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}},
            {"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
             "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}
        ],
        "book": [], "views": [], "datums": [], "substitutions": []
    }))?;
    store.create_project(
        ProductDraft {
            project,
            bom: vec![bom_line(2, "PART-1", 2)],
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: MatchReport {
                lines: Vec::new(),
                unmatched_occurrences: Vec::new(),
            },
            allocations: Vec::new(),
            findings: Vec::new(),
        },
        &[],
        None,
        None,
    )?;
    let recipe = |count| RecipeUpdate {
        by: "工程师".into(),
        base_version: None,
        basis: "按工艺要求裁定".into(),
        kind: OperationKind::Assembly,
        hsf: false,
        esd: false,
        no_new_material: false,
        steps: vec!["装入支架".into()],
        materials: vec![RecipeMaterial::Bom {
            bom_row: 2,
            sheet: None,
            name: None,
            quantity: Quantity::Count { value: count },
            basis: Source {
                kind: SourceKind::Engineer,
                reference: "工艺卡".into(),
                note: None,
            },
        }],
        parameters: Vec::new(),
    };
    store.save_recipe(ID, "OP1", recipe(2))?;
    let Err(err) = store.save_recipe(ID, "OP2", recipe(1)) else {
        return Err("超过整机用量的分料不应保存".into());
    };
    let message = err.to_string();
    assert!(
        message.contains("整机用量 2：已分给 OP1 2，本页要分 1") && message.contains("restated"),
        "{message}"
    );
    Ok(())
}

/// 调试物料单与生产物料清单的行号和层级序号会重复，按表名和行号分料，来源各自回到原表；
/// 复审对账也把调试物料单的行算进去，缺料记在带表名的编号上。
#[test]
fn other_bom_sheet_rows_are_allocated_by_sheet_and_row() -> TestResult {
    let (_dir, mut store) = store()?;
    let project: Project = serde_json::from_value(json!({
        "id": ID, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [{"id": "OP2", "code": "OP2", "name": "预制盖板", "kind": "prefabrication",
                   "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}],
        "book": [], "views": [], "datums": [], "substitutions": []
    }))?;
    let mut main = bom_line(2, "PART-1", 2);
    main.specification = Some("M3 螺母".into());
    let mut tuning = bom_line(2, "TUNE-1", 3);
    tuning.name = "调谐螺杆".into();
    tuning.source.reference = "调试物料单第2行".into();
    store.create_project(
        ProductDraft {
            project,
            bom: vec![main],
            bom_fields: Vec::new(),
            bom_sheets: vec![BomSheet {
                name: "调试物料单".into(),
                fields: Vec::new(),
                parent_row: None,
                lines: vec![tuning],
                error: None,
            }],
            matches: MatchReport {
                lines: Vec::new(),
                unmatched_occurrences: Vec::new(),
            },
            allocations: Vec::new(),
            findings: Vec::new(),
        },
        &[],
        None,
        None,
    )?;
    let basis = Source {
        kind: SourceKind::Engineer,
        reference: "工艺卡".into(),
        note: None,
    };
    let material = |sheet: Option<&str>, row: u32, count: u32| RecipeMaterial::Bom {
        bom_row: row,
        sheet: sheet.map(str::to_owned),
        name: None,
        quantity: Quantity::Count { value: count },
        basis: basis.clone(),
    };
    let recipe = |materials| RecipeUpdate {
        by: "工程师".into(),
        base_version: None,
        basis: "按工艺要求裁定".into(),
        kind: OperationKind::Prefabrication,
        hsf: false,
        esd: false,
        no_new_material: false,
        steps: vec!["穿调谐螺杆".into()],
        materials,
        parameters: Vec::new(),
    };
    if store
        .save_recipe(ID, "OP2", recipe(vec![material(Some("调试物料单"), 9, 1)]))
        .is_ok()
    {
        return Err("调试物料单没有的行不应能分料".into());
    }
    let page = store.save_recipe(
        ID,
        "OP2",
        recipe(vec![
            material(None, 2, 2),
            material(Some("调试物料单"), 2, 2),
        ]),
    )?;
    let lines: Vec<_> = page
        .materials
        .iter()
        .map(|m| {
            (
                m.part_no.as_str(),
                m.name.as_str(),
                m.sources[0].reference.as_str(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            ("PART-1", "支架\\M3 螺母", "第2行"),
            ("TUNE-1", "调谐螺杆", "调试物料单第2行"),
        ]
    );

    let rev = store.generate(ID)?;
    let review = store.review(ID)?;
    let audit = review
        .audits
        .iter()
        .find(|a| a.revision == rev.number)
        .ok_or("没有复审")?;
    let allocation: Vec<_> = audit
        .findings
        .iter()
        .filter(|f| f.id.ends_with(":allocation"))
        .map(|f| (f.id.as_str(), f.expected.as_deref(), f.actual.as_deref()))
        .collect();
    assert_eq!(
        allocation,
        [("bom:调试物料单:2:allocation", Some("3"), Some("2"))]
    );
    Ok(())
}

/// 带 STEP 的导入项目里，页上物料有图号完全一致的实例而图位全空，起草任务核验不通过；
/// 挂上图后通过。
#[test]
fn draft_task_needs_a_panel_when_its_material_has_a_step_instance() -> TestResult {
    let (dir, mut store) = store()?;
    let project: Project = serde_json::from_value(json!({
        "id": ID, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [{"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
                   "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}],
        "book": [], "views": [], "datums": [], "substitutions": []
    }))?;
    let step = dir.path().join("assembly.stp");
    fs::write(&step, "ISO-10303-21;\nEND-ISO-10303-21;")?;
    store.create_project(
        ProductDraft {
            project,
            bom: vec![bom_line(2, "PART-1", 1)],
            bom_fields: Vec::new(),
            bom_sheets: Vec::new(),
            matches: MatchReport {
                lines: vec![BomMatch {
                    row: 2,
                    candidates: vec![MatchCandidate {
                        occurrence_id: "1/1".into(),
                        path: vec!["整机:1".into(), "支架:1".into()],
                        body_count: 1,
                        basis: MatchBasis::Drawing {
                            drawing_no: "DWG-1".into(),
                            needs_confirmation: false,
                        },
                        rank: 1,
                    }],
                }],
                unmatched_occurrences: Vec::new(),
            },
            allocations: Vec::new(),
            findings: Vec::new(),
        },
        &[SourceFile {
            name: "assembly.stp",
            path: &step,
        }],
        Some(0),
        None,
    )?;
    store.save_recipe(
        ID,
        "OP2",
        RecipeUpdate {
            by: "工程师".into(),
            base_version: None,
            basis: "按工艺要求裁定".into(),
            kind: OperationKind::Assembly,
            hsf: false,
            esd: false,
            no_new_material: false,
            steps: vec!["装入支架 PART-1".into()],
            materials: vec![RecipeMaterial::Bom {
                bom_row: 2,
                sheet: None,
                name: None,
                quantity: Quantity::Count { value: 1 },
                basis: Source {
                    kind: SourceKind::Engineer,
                    reference: "工艺卡".into(),
                    note: None,
                },
            }],
            parameters: Vec::new(),
        },
    )?;

    let model = ModelRef {
        provider_id: "local".into(),
        model: "test-model".into(),
    };
    let agent = Actor::Agent {
        model: model.clone(),
    };
    let cid = store
        .create_conversation("起草", Some(ID), ChatMode::Dispatch, model.clone())?
        .id;
    let message = UserMessage {
        text: "起草".into(),
        mentions: Vec::new(),
        focus: None,
        attachments: Vec::new(),
    };
    let turn = store
        .start_turn(&cid, message, ChatMode::Dispatch, model)?
        .id;
    let draft = |store: &mut Store| -> Result<String, Box<dyn Error>> {
        let task = store.add_task(
            &cid,
            Some(&turn),
            &agent,
            NewTask {
                title: "起草 OP2".into(),
                done_when: "分料、正文和配图齐全".into(),
                step: FlowStep::Draft,
                depends_on: Vec::new(),
                operation_ids: vec!["OP2".into()],
            },
        )?;
        store.update_task(&cid, &task.id, Some(&turn), &agent, TaskChange::Start)?;
        store.submit_task(&cid, &task.id, Some(&turn), &agent)?;
        Ok(task.id)
    };

    let first = draft(&mut store)?;
    let rev = store.generate(ID)?;
    let verdicts = store.verify_waiting(ID, &rev)?;
    let unillustrated = verdicts
        .iter()
        .find(|v| v.task.id == first)
        .ok_or("任务没有被核验")?;
    assert_eq!(unillustrated.task.state, TaskState::InProgress);
    assert!(
        unillustrated
            .problems
            .iter()
            .any(|p| p.contains("图位都空着")),
        "{:?}",
        unillustrated.problems
    );
    store.update_task(&cid, &first, Some(&turn), &agent, TaskChange::Cancel)?;

    let mut page = store.page(ID, "OP2")?;
    let media = store.project_file(ID, "media")?;
    fs::create_dir_all(&media)?;
    fs::write(media.join("op2.png"), b"panel-image")?;
    page.panels.push(Panel {
        id: "Panel_OP2_0".into(),
        view_id: "Panel_OP2_0".into(),
        image: "media/op2.png".into(),
        rect: Rect {
            x: 0,
            y: 0,
            cx: 1,
            cy: 1,
        },
    });
    let project = store.project(ID)?;
    store.put_project(&project, &[page])?;

    let second = draft(&mut store)?;
    let rev = store.generate(ID)?;
    let illustrated = store
        .verify_waiting(ID, &rev)?
        .into_iter()
        .find(|v| v.task.id == second)
        .ok_or("任务没有被核验")?;
    assert!(
        !illustrated
            .problems
            .iter()
            .any(|p| p.contains("图位都空着")),
        "{:?}",
        illustrated.problems
    );
    Ok(())
}
