//! 用合成数据检查 JSON 形状与往返一致。

use std::collections::BTreeMap;
use std::error::Error;

use serde_json::json;
use sop_model::*;

type TestResult = Result<(), Box<dyn Error>>;

fn source(reference: &str) -> Source {
    Source {
        kind: SourceKind::ControlledSop,
        reference: reference.to_owned(),
        note: None,
    }
}

fn sample_page() -> Page {
    Page {
        id: "OP-20".into(),
        operation_id: "OP-20".into(),
        sheet_name: "OP-20".into(),
        layout_id: "a3-landscape".into(),
        header: PageHeader {
            product: "示例滤波器".into(),
            operation_code: "OP-20".into(),
            operation_name: "装配盖板".into(),
            hsf: true,
            esd: false,
            key_station: false,
        },
        materials: vec![
            MaterialLine {
                seq: 1,
                part_no: "【OP-10】".into(),
                name: "预制好的组件".into(),
                role: MaterialRole::Restated {
                    from_operation: "OP-10".into(),
                },
                qty_page: Quantity::Count { value: 2 },
                qty_product: None,
                occurrences: vec![],
                sources: vec![source("OP-20!B13")],
            },
            MaterialLine {
                seq: 2,
                part_no: "SP-0001".into(),
                name: "螺钉".into(),
                role: MaterialRole::Direct,
                qty_page: Quantity::Count { value: 4 },
                qty_product: Some(Quantity::Count { value: 12 }),
                occurrences: vec!["/root/cover/screw:1".into()],
                sources: vec![source("OP-20!B14")],
            },
            MaterialLine {
                seq: 3,
                part_no: "CM-0001".into(),
                name: "螺纹胶".into(),
                role: MaterialRole::Consumable,
                qty_page: Quantity::AsNeeded,
                qty_product: None,
                occurrences: vec![],
                sources: vec![],
            },
        ],
        standard: Some("《生产工艺要求》".into()),
        steps: vec!["检查物料是否配套。".into()],
        mutual_check: vec![],
        self_check: vec!["螺钉是否打花。".into()],
        notes: vec![],
        technical_requirements: vec![],
        parameters: vec![Parameter {
            name: "螺钉扭矩".into(),
            value: "16.5±0.5".into(),
            unit: Some("kgf.cm".into()),
            sources: vec![source("OP-20!M38")],
            inherited_from: None,
        }],
        tools: vec![ToolLine {
            seq: 1,
            name: "电批".into(),
            qty: Quantity::Count { value: 1 },
            tool_id: None,
        }],
        panels: vec![Panel {
            id: "panel-0".into(),
            view_id: "view-0".into(),
            image: "media/panel-0.png".into(),
            rect: Rect {
                x: 0,
                y: 0,
                cx: 3_600_000,
                cy: 2_700_000,
            },
        }],
        callouts: vec![Callout {
            id: "callout-0".into(),
            panel_id: "panel-0".into(),
            text: "螺钉×4".into(),
            rect: Rect {
                x: 100,
                y: 100,
                cx: 1_000_000,
                cy: 300_000,
            },
            tip: Point { x: 50, y: 60 },
            anchor_id: None,
        }],
        overview: Some(OverviewUse::MissingLocalView {
            reason: "缺少紧固件的装配实例".into(),
        }),
        continuation: None,
        overrides: vec![FieldOverride {
            field: FieldRef::Text {
                section: TextSection::Steps,
                index: Some(0),
            },
            before: "检查物料。".into(),
            after: "检查物料是否配套。".into(),
            basis: Source {
                kind: SourceKind::Engineer,
                reference: "评审意见".into(),
                note: Some("措辞统一".into()),
            },
            revision: 2,
        }],
        document: DocumentInfo {
            number: "DOC-001".into(),
            template_no: "TPL-01".into(),
            page: 1,
            pages: 1,
        },
        signoff: Signoff::default(),
        history: vec![HistoryEntry {
            version: "V1.00".into(),
            description: "初始版本".into(),
            date: "2026/01/01".into(),
        }],
    }
}

#[test]
fn page_round_trips() -> TestResult {
    let page = sample_page();
    let text = serde_json::to_string(&page)?;
    let back: Page = serde_json::from_str(&text)?;
    assert_eq!(page, back);
    Ok(())
}

#[test]
fn page_uses_camel_case_and_kind_tags() -> TestResult {
    let value = serde_json::to_value(sample_page())?;
    assert_eq!(value["operationId"], "OP-20");
    assert_eq!(value["header"]["keyStation"], false);
    assert_eq!(
        value["materials"][0]["role"],
        json!({ "kind": "restated", "fromOperation": "OP-10" })
    );
    assert_eq!(
        value["materials"][0]["qtyPage"],
        json!({ "kind": "count", "value": 2 })
    );
    assert_eq!(
        value["materials"][2]["qtyPage"],
        json!({ "kind": "asNeeded" })
    );
    assert_eq!(
        value["overview"],
        json!({ "kind": "missingLocalView", "reason": "缺少紧固件的装配实例" })
    );
    assert_eq!(
        value["overrides"][0]["field"],
        json!({ "kind": "text", "section": "steps", "index": 0 })
    );
    // 空的可选字段不写出。
    assert!(value.get("continuation").is_none());
    assert!(value["signoff"].as_object().is_some_and(|o| o.is_empty()));
    Ok(())
}

#[test]
fn work_states_round_trip() -> TestResult {
    let finding = Finding {
        id: "f-1".into(),
        severity: Severity::Blocking,
        page_id: Some("OP-20".into()),
        target: FieldRef::Material {
            part_no: "SP-0001".into(),
            attr: MaterialAttr::QtyPage,
        },
        message: "本工序用量与装配实例数不符".into(),
        expected: Some("4".into()),
        actual: Some("5".into()),
        sources: vec![source("BOM!12")],
    };
    let states = vec![
        WorkState::Draft,
        WorkState::Generating {
            step: "渲染".into(),
            done: 1,
            total: 3,
        },
        WorkState::Failed {
            reason: "几何引擎无响应".into(),
        },
        WorkState::Conflict {
            findings: vec![finding.clone()],
        },
        WorkState::NeedsConfirmation {
            findings: vec![finding],
        },
        WorkState::ReadyForReview,
        WorkState::Signed { revision: 3 },
    ];
    let text = serde_json::to_string(&states)?;
    let back: Vec<WorkState> = serde_json::from_str(&text)?;
    assert_eq!(states, back);

    let value = serde_json::to_value(&states)?;
    assert_eq!(
        value[1],
        json!({ "kind": "generating", "step": "渲染", "done": 1, "total": 3 })
    );
    assert_eq!(value[4]["kind"], "needsConfirmation");
    assert_eq!(value[4]["findings"][0]["target"]["partNo"], "SP-0001");
    assert_eq!(value[4]["findings"][0]["target"]["attr"], "qtyPage");
    Ok(())
}

#[test]
fn views_round_trip() -> TestResult {
    let views = vec![
        View {
            id: "view-cad".into(),
            purpose: ViewPurpose::LocalAssembly,
            source: ViewSource::Cad {
                recipe: Box::new(CadRecipe {
                    style: None,
                    direction: None,
                    selectors: vec![Selector {
                        occurrence_path: "/root/cover".into(),
                        role: SelectorRole::Focus,
                    }],
                    camera: Camera {
                        eye: [0.0, 0.0, 300.0],
                        target: [0.0, 0.0, 0.0],
                        up: [0.0, 1.0, 0.0],
                        projection: Projection::Orthographic,
                        scale: 120.0,
                    },
                    resolution: [1600, 1200],
                    crop: Some(PixelRect {
                        x: 10,
                        y: 10,
                        width: 800,
                        height: 600,
                    }),
                    units: LengthUnit::Millimeter,
                    intent: "盖板四角螺钉位置".into(),
                    side: Side::Both,
                    verified: vec![],
                    explode: Some(Explode {
                        direction: Some([0.0, 0.0, 1.0]),
                        distance: Some(25.0),
                    }),
                    section: Some(SectionPlane {
                        origin: [0.0, 0.0, 5.0],
                        normal: [0.0, 0.0, 1.0],
                    }),
                }),
            },
            datum_id: Some("datum-mid".into()),
            anchors: vec![Anchor3d {
                id: "a-1".into(),
                point: [1.0, 2.0, 3.0],
                occurrence_path: None,
            }],
        },
        View {
            id: "view-old".into(),
            purpose: ViewPurpose::Overview,
            source: ViewSource::Historical {
                asset: "media/old.png".into(),
                reason: "历史图没有相机参数".into(),
            },
            datum_id: None,
            anchors: vec![],
        },
        View {
            id: "view-card".into(),
            purpose: ViewPurpose::Wiring,
            source: ViewSource::FigureCard {
                template: "wiring-basic".into(),
                values: BTreeMap::from([("线色".to_owned(), "红".to_owned())]),
            },
            datum_id: None,
            anchors: vec![],
        },
    ];
    let text = serde_json::to_string(&views)?;
    let back: Vec<View> = serde_json::from_str(&text)?;
    assert_eq!(views, back);

    let value = serde_json::to_value(&views)?;
    assert_eq!(value[0]["source"]["kind"], "cad");
    assert_eq!(
        value[0]["source"]["recipe"]["selectors"][0]["occurrencePath"],
        "/root/cover"
    );
    let recipe = &value[0]["source"]["recipe"];
    assert_eq!(
        recipe["explode"],
        json!({ "direction": [0.0, 0.0, 1.0], "distance": 25.0 })
    );
    assert_eq!(
        recipe["section"],
        json!({ "origin": [0.0, 0.0, 5.0], "normal": [0.0, 0.0, 1.0] })
    );
    // 没有爆炸和剖切的旧配方照样能读，两项为空，写出时也不带。
    let mut plain = recipe.clone();
    if let Some(fields) = plain.as_object_mut() {
        fields.remove("explode");
        fields.remove("section");
    }
    let old: CadRecipe = serde_json::from_value(plain)?;
    assert_eq!((old.explode, old.section), (None, None));
    let written = serde_json::to_value(&old)?;
    assert!(written.get("explode").is_none() && written.get("section").is_none());
    assert_eq!(value[1]["source"]["kind"], "historical");
    assert_eq!(value[2]["source"]["kind"], "figureCard");
    Ok(())
}

#[test]
fn review_history_round_trips() -> TestResult {
    let history = ReviewHistory {
        subject: "DOC-001".into(),
        revisions: vec![
            Revision {
                number: 1,
                origin: RevisionOrigin::Generated,
                file: StoredFile {
                    path: "revisions/1.xlsx".into(),
                    sha256: "00".repeat(32),
                    size: 1024,
                },
                created_at: "2026-12-01T08:00:00+08:00".into(),
                parent: None,
                output_skipped: None,
            },
            Revision {
                number: 2,
                origin: RevisionOrigin::ExcelReturn {
                    file_name: "returned.xlsx".into(),
                },
                file: StoredFile {
                    path: "revisions/2.xlsx".into(),
                    sha256: "11".repeat(32),
                    size: 1030,
                },
                created_at: "2026-12-02T08:00:00+08:00".into(),
                parent: Some(1),
                output_skipped: None,
            },
        ],
        diffs: vec![FileDiff {
            from: 1,
            to: 2,
            changes: vec![
                FileChange::Field {
                    page_id: "OP-20".into(),
                    field: FieldRef::Parameter {
                        name: "螺钉扭矩".into(),
                    },
                    before: "16.5±0.5".into(),
                    after: String::new(),
                    source: None,
                    covered: true,
                },
                FileChange::FileOnly {
                    page_id: None,
                    description: "第 20 行行高改变".into(),
                },
            ],
        }],
        audits: vec![AuditResult {
            revision: 2,
            verdict: Verdict::Blocked,
            findings: vec![],
        }],
        confirmations: vec![],
        signatures: vec![Signature {
            revision: 1,
            sha256: "00".repeat(32),
            name: "示例签署人".into(),
            role: SignRole::Drafter,
            signed_at: "2026-12-01T09:00:00+08:00".into(),
        }],
    };
    let text = serde_json::to_string(&history)?;
    let back: ReviewHistory = serde_json::from_str(&text)?;
    assert_eq!(history, back);

    let value = serde_json::to_value(&history)?;
    assert_eq!(
        value["revisions"][1]["origin"],
        json!({ "kind": "excelReturn", "fileName": "returned.xlsx" })
    );
    assert_eq!(value["diffs"][0]["changes"][0]["pageId"], "OP-20");
    assert_eq!(
        value["diffs"][0]["changes"][1],
        json!({ "kind": "fileOnly", "description": "第 20 行行高改变" })
    );
    Ok(())
}

fn agent() -> Actor {
    Actor::Agent {
        model: ModelRef {
            provider_id: "local".into(),
            model: "model-a".into(),
        },
    }
}

fn event(seq: u64, actor: Actor, body: EventBody) -> ChatEvent {
    ChatEvent {
        conversation_id: "c1".into(),
        seq,
        turn_id: Some("t1".into()),
        actor,
        at: "2026-12-04T09:00:00+08:00".into(),
        body,
    }
}

#[test]
fn chat_events_round_trip() -> TestResult {
    let write = PageWrite {
        id: "w1".into(),
        project_id: "p1".into(),
        page_id: "OP-20".into(),
        turn_id: "t1".into(),
        actor: Actor::SubAgent {
            agent_id: "a1".into(),
        },
        target: FieldRef::Material {
            part_no: "SP-0001".into(),
            attr: MaterialAttr::QtyPage,
        },
        before: "2".into(),
        after: "4".into(),
        rationale: "按 BOM 用量".into(),
        sources: vec![source("BOM!C7")],
        base_version: 3,
        at: "2026-12-04T09:00:05+08:00".into(),
        state: WriteState::Draft,
    };
    let events = vec![
        event(
            1,
            Actor::Engineer { name: None },
            EventBody::TurnStarted {
                message: UserMessage {
                    text: "把 OP-20 的物料补齐".into(),
                    mentions: vec![Reference::Operation {
                        operation_id: "OP-20".into(),
                    }],
                    focus: None,
                    attachments: vec![],
                },
                mode: ChatMode::Dispatch,
                model: ModelRef {
                    provider_id: "local".into(),
                    model: "model-a".into(),
                },
            },
        ),
        event(
            2,
            agent(),
            EventBody::ToolResult {
                call_id: "k1".into(),
                outcome: ToolOutcome::Blocked {
                    reason: "问答模式只读".into(),
                    code: None,
                },
                output: String::new(),
                workbook: None,
                render_job_id: None,
                cad_question: None,
                pages: vec![],
            },
        ),
        event(
            3,
            agent(),
            EventBody::Ask {
                question_id: "q1".into(),
                prompt: "OP-20 的螺钉用量按哪份？".into(),
                options: vec![AskOption {
                    label: "按 BOM".into(),
                    sources: vec![source("BOM!C7")],
                }],
                findings: vec!["bom:7:count".into()],
                cad_selection: None,
            },
        ),
        event(
            4,
            agent(),
            EventBody::Task {
                task: LedgerTask {
                    id: "k2".into(),
                    conversation_id: "c1".into(),
                    title: "补齐 OP-20 物料".into(),
                    done_when: "物料与 BOM 一致".into(),
                    step: FlowStep::Draft,
                    depends_on: vec![],
                    state: TaskState::AwaitingAnswer {
                        question_id: "q1".into(),
                    },
                    operation_ids: vec!["OP-20".into()],
                    job_id: None,
                },
            },
        ),
        event(
            5,
            Actor::Studio,
            EventBody::Stalled {
                idle_secs: 90,
                repeat: Some(RepeatedCall {
                    title: "读取 OP-20".into(),
                    count: 4,
                }),
            },
        ),
        event(6, Actor::Studio, EventBody::Write { write }),
    ];
    let text = serde_json::to_string(&events)?;
    let back: Vec<ChatEvent> = serde_json::from_str(&text)?;
    assert_eq!(events, back);

    let value = serde_json::to_value(&events)?;
    assert_eq!(value[0]["actor"], json!({ "kind": "engineer" }));
    assert_eq!(value[0]["body"]["mode"], "dispatch");
    assert_eq!(
        value[0]["body"]["message"]["mentions"][0],
        json!({ "kind": "operation", "operationId": "OP-20" })
    );
    assert_eq!(
        value[1]["body"]["outcome"],
        json!({ "kind": "blocked", "reason": "问答模式只读" })
    );
    assert_eq!(value[2]["body"]["kind"], "ask");
    assert_eq!(value[2]["body"]["questionId"], "q1");
    assert_eq!(value[2]["body"]["findings"], json!(["bom:7:count"]));
    assert_eq!(
        value[3]["body"]["task"]["state"],
        json!({ "kind": "awaitingAnswer", "questionId": "q1" })
    );
    assert!(value[3]["body"]["task"].get("jobId").is_none());
    assert_eq!(
        value[4]["body"],
        json!({
            "kind": "stalled",
            "idleSecs": 90,
            "repeat": { "title": "读取 OP-20", "count": 4 }
        })
    );
    let written = &value[5]["body"]["write"];
    assert_eq!(
        written["actor"],
        json!({ "kind": "subAgent", "agentId": "a1" })
    );
    assert_eq!(
        written["target"],
        json!({ "kind": "material", "partNo": "SP-0001", "attr": "qtyPage" })
    );
    assert_eq!(written["baseVersion"], 3);
    assert_eq!(written["state"], json!({ "kind": "draft" }));

    // 旧账本项带返工轮数、停在核验中，照样能读。
    let legacy: LedgerTask = serde_json::from_value(json!({
        "id": "k1", "conversationId": "c1", "title": "补齐 OP-20 物料", "doneWhen": "",
        "step": "draft", "dependsOn": [], "state": {"kind": "verifying"}, "rework": 2,
        "operationIds": ["OP-20"]
    }))?;
    assert_eq!(legacy.state, TaskState::Verifying);
    Ok(())
}

#[test]
fn replaying_legacy_model_output_does_not_invent_a_workbook() -> TestResult {
    let old = json!({
        "kind": "toolResult", "callId": "old", "outcome": {"kind": "ok"},
        "output": r#"{"revision":1,"sha256":"example"}"#, "pages": []
    });
    let replay: EventBody = serde_json::from_value(old.clone())?;
    assert!(matches!(
        replay,
        EventBody::ToolResult { workbook: None, .. }
    ));
    assert_eq!(serde_json::to_value(replay)?, old);
    Ok(())
}
