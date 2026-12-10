//! 以真实本机 TCP 从公开 STEP 到两道工序出图、历史导出和回传重试。
//! 需要 SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT；不启动 Rebon、外部模型、浏览器或 Excel。

#[allow(dead_code, reason = "只复用合成路线和 BOM，不使用 Axum 的上传辅助")]
mod sample;

use std::{env, error::Error, fs, path::PathBuf, time::Duration};

use reqwest::{Client, Method, Response, StatusCode, Url, header, redirect::Policy};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sop_model::{
    AuditResult, Confirmation, FieldRef, FileChange, FolderImport, FolderState, Page, Project,
    ReviewState, Revision, RevisionOrigin, RevisionReceipt, SelectorRole, ShapeKind, Side,
    SignGate, SignRole, Signature, TextSection, Verdict, ViewSource, WorkState,
};
use sop_server::{ErrorBody, RenderJob, RenderJobState, router, serve};
use sop_store::{IngestRecord, Store, sha256_hex};
use sop_writer::{
    BookView, CellRef, SourceBook,
    drawing::Drawing,
    package::{parse_rels, rels_path, resolve_target},
};
use tempfile::tempdir;
use tokio::{
    net::TcpListener,
    time::{Instant, sleep},
};

type TestResult = Result<(), Box<dyn Error>>;

const STEP_SHA: &str = "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const RETURNED_NOTE: &str = "合成回传：检查装配方向";
const RETURNED_NAME: &str = "returned.xlsx";
const INITIAL_STEP: &str = "按工序图确认装配位置";
const REISSUED_STEP: &str = "核对正面图后确认第二道工序";
const APPROVER: &str = "合成验收批准人";

enum Workflow {
    ReturnRetry,
    ReissuedHistory,
}

struct Http {
    client: Client,
    origin: Url,
}

impl Http {
    async fn get(&self, path: &str) -> Result<Response, Box<dyn Error>> {
        Ok(self.client.get(self.origin.join(path)?).send().await?)
    }

    async fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T, Box<dyn Error>> {
        response_json(self.get(path).await?, StatusCode::OK).await
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Value,
        status: StatusCode,
    ) -> Result<T, Box<dyn Error>> {
        let response = self
            .client
            .request(Method::POST, self.origin.join(path)?)
            .header(header::ORIGIN, self.origin.origin().ascii_serialization())
            .header(header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&body)?)
            .send()
            .await?;
        response_json(response, status).await
    }
}

async fn response_json<T: DeserializeOwned>(
    response: Response,
    expected: StatusCode,
) -> Result<T, Box<dyn Error>> {
    let status = response.status();
    let url = response.url().path().to_owned();
    let bytes = response.bytes().await?;
    assert_eq!(
        status,
        expected,
        "{url}: {}",
        String::from_utf8_lossy(&bytes)
    );
    Ok(serde_json::from_slice(&bytes)?)
}

#[tokio::test]
#[ignore = "需要公开 cylinder_twice STEP 和仓库固定的真实 SolidCraft CLI；设置 SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn public_step_folder_to_two_workbook_pictures_and_excel_return_over_http() -> TestResult {
    run(Workflow::ReturnRetry).await
}

#[tokio::test]
#[ignore = "需要公开 cylinder_twice STEP 和仓库固定的真实 SolidCraft CLI；设置 SOP_PUBLIC_STEP 与 SOP_SOLIDCRAFT"]
async fn reissued_workbook_keeps_historical_images_and_approval_over_http() -> TestResult {
    run(Workflow::ReissuedHistory).await
}

async fn run(workflow: Workflow) -> TestResult {
    let solidcraft = PathBuf::from(env::var_os("SOP_SOLIDCRAFT").ok_or("缺少 SOP_SOLIDCRAFT")?)
        .canonicalize()?;
    let version = sop_ingest::SolidCraft::new(&solidcraft).version()?;
    let manifest: Value = serde_json::from_str(include_str!("../../../scripts/sidecars.json"))?;
    let pin = manifest["x86_64-pc-windows-msvc"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "solidcraft-cli"))
        .and_then(|item| item["version"].as_str())
        .ok_or("缺少当前 SolidCraft 固定版本")?;
    assert_eq!(version, pin);
    let step = fs::read(env::var_os("SOP_PUBLIC_STEP").ok_or("缺少 SOP_PUBLIC_STEP")?)?;
    assert_eq!(sha256_hex(&step), STEP_SHA, "不是上游钉定的公开 STEP");

    let dir = tempdir()?;
    let folder = dir.path().join("public-step");
    fs::create_dir(&folder)?;
    fs::write(folder.join("route.csv"), sample::ROUTE)?;
    fs::write(folder.join("public.stp"), step)?;
    fs::write(
        folder.join("bom.xlsx"),
        sample::bom_xlsx_rows(
            &[
                ["PART-1", "1", "支架", "1", "PC"],
                ["PART-2", "2", "支架", "1", "PC"],
            ],
            Some("cylinder_twice"),
        )?,
    )?;

    let app = router(
        Store::open(dir.path().join("store"))?,
        None,
        Some(solidcraft),
    )?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let http = Http {
        origin: Url::parse(&format!("http://{}/", listener.local_addr()?))?,
        client: Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?,
    };
    let server = tokio::spawn(serve(listener, app));
    let result = exercise(&http, folder, workflow).await;
    server.abort();
    let _ = server.await;
    result
}

async fn exercise(http: &Http, folder: PathBuf, workflow: Workflow) -> TestResult {
    let started = Instant::now();
    let opened: Project = http
        .post("/api/folders/open", json!({"path": folder}), StatusCode::OK)
        .await?;
    let project = format!("/api/projects/{}", opened.id);
    let imported = wait_import(http, &project).await?;
    let report: IngestRecord = http.read(&format!("{project}/ingest")).await?;
    assert_eq!(report.matches.lines.len(), 2);
    assert!(report.sources.iter().any(|file| file.sha256 == STEP_SHA));
    assert!(report.allocations.is_empty(), "同名实例不能自动分配到工序");
    assert!(
        report
            .matches
            .lines
            .iter()
            .all(|line| line.candidates.len() == 2)
    );
    let a = &report.matches.lines[0].candidates[0];
    let b = &report.matches.lines[1].candidates[1];
    assert_ne!(a.occurrence_id, b.occurrence_id);
    let a_name = a.path.last().ok_or("第一候选缺少实例名称")?;
    let b_name = b.path.last().ok_or("第二候选缺少实例名称")?;
    assert_eq!(placement_name(a_name), placement_name(b_name));
    assert!(a.body_count > 0 && b.body_count > 0);
    eprintln!("STEP/import: {:?}", started.elapsed());

    let pages: Vec<Page> = http.read(&format!("{project}/pages")).await?;
    let mut saved = Vec::new();
    let mut images = Vec::new();
    for (code, part, row, figure) in [
        (
            "A01",
            "PART-1",
            2,
            CadFigure {
                focus: &a.occurrence_id,
                side: Side::Front,
                context: &[],
            },
        ),
        (
            "A02",
            "PART-2",
            3,
            CadFigure {
                focus: &b.occurrence_id,
                side: Side::Back,
                context: &[&a.occurrence_id],
            },
        ),
    ] {
        let page = pages
            .iter()
            .find(|p| p.header.operation_code == code)
            .ok_or("缺少工序")?;
        assert_eq!(page.layout_id, "a3-landscape");
        save_recipe(http, &project, page, row, INITIAL_STEP).await?;
        let (finished, image) = render_figure(http, &project, page, part, figure).await?;
        saved.push(finished);
        images.push(image);
    }
    assert_ne!(images[0].sha256, images[1].sha256, "两个工序共用了同一张图");

    let review_uri = format!("{project}/review");
    let before_generate: ReviewState = http.read(&review_uri).await?;
    assert!(before_generate.history.revisions.is_empty());
    assert!(before_generate.history.signatures.is_empty());

    let t = Instant::now();
    let revision: Revision = http
        .post(&format!("{project}/generate"), json!({}), StatusCode::OK)
        .await?;
    assert_eq!(revision.number, 1);
    assert!(matches!(revision.origin, RevisionOrigin::Generated));
    assert_eq!(revision.output_skipped, None);
    let download = |number| format!("{project}/revisions/{number}/file");
    let original = workbook(http, &download(1)).await?;
    assert_eq!(revision.file.sha256, sha256_hex(&original));
    for image in &images {
        assert_picture(&original, image)?;
    }
    let exported = fs::read_dir(folder.join(imported.output_dir))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let [export] = exported.as_slice() else {
        return Err(format!("输出目录需正好一份生成工作簿，实为 {exported:?}").into());
    };
    assert_eq!(fs::read(export)?, original);
    eprintln!(
        "Generated XLSX: {:?}, {}",
        t.elapsed(),
        revision.file.sha256
    );

    if matches!(workflow, Workflow::ReissuedHistory) {
        return exercise_reissue(
            http,
            &project,
            [&saved[0], &saved[1]],
            [&images[0], &images[1]],
            &revision,
            &original,
            &b.occurrence_id,
        )
        .await;
    }

    let signature: Signature = http
        .post(
            &format!("{project}/revisions/1/sign"),
            json!({"sha256": revision.file.sha256, "name": "首版复审人", "role": "approver"}),
            StatusCode::OK,
        )
        .await?;
    assert_eq!(
        (signature.revision, &signature.sha256),
        (1, &revision.file.sha256)
    );
    let signed_receipt: RevisionReceipt =
        http.read(&format!("{project}/revisions/1/receipt")).await?;
    assert_eq!(signed_receipt.xlsx_sha256, signature.sha256);
    let before_return: ReviewState = http.read(&review_uri).await?;
    assert_eq!(before_return.history.revisions, vec![revision.clone()]);
    assert_eq!(before_return.history.signatures, vec![signature.clone()]);
    let project_before_return: Project = http.read(&project).await?;

    let changed = edit_return_note(&original, &images[1].sheet)?;
    // 模拟一次中断的文件复制：保留真实文件名、类型与 ZIP 文件头，只丢失文件末尾。
    let incomplete_copy = changed[..changed.len() / 2].to_vec();
    let error: ErrorBody = response_json(
        upload_return(http, &project, incomplete_copy).await?,
        StatusCode::BAD_REQUEST,
    )
    .await?;
    assert!(
        error.error.contains("复审读不了这个文件"),
        "回传失败须说明文件读不了：{}",
        error.error
    );
    let after_rejection: ReviewState = http.read(&review_uri).await?;
    assert_eq!(after_rejection, before_return, "失败不能修改签审历史或门禁");
    let unchanged_project: Project = http.read(&project).await?;
    assert_eq!(
        unchanged_project, project_before_return,
        "失败不能修改工序状态"
    );
    let unchanged_pages: Vec<Page> = http.read(&format!("{project}/pages")).await?;
    assert_eq!(unchanged_pages, saved, "两道工序配方须同时留在原状态");
    assert_eq!(workbook(http, &download(1)).await?, original);
    assert_eq!(fs::read(export)?, original);
    let missing: ErrorBody =
        response_json(http.get(&download(2)).await?, StatusCode::NOT_FOUND).await?;
    assert!(missing.error.contains("修订 2"));
    eprintln!("Rejected incomplete workbook: HTTP 400, original R1 and two operations intact");

    let returned: Revision = response_json(
        upload_return(http, &project, changed.clone()).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!((returned.number, returned.parent), (2, Some(1)));
    assert_eq!(
        returned.origin,
        RevisionOrigin::ExcelReturn {
            file_name: RETURNED_NAME.to_owned(),
        }
    );
    assert_eq!(returned.file.sha256, sha256_hex(&changed));
    assert_ne!(returned.file.sha256, revision.file.sha256);
    let archived = workbook(http, &download(2)).await?;
    assert_eq!(archived, changed, "回传不能重写工作簿");
    assert_eq!(workbook(http, &download(1)).await?, original);
    for image in &images {
        assert_picture(&archived, image)?;
    }
    let returned_book = BookView::open(&archived)?;
    assert_eq!(
        returned_book
            .sheet(&images[1].sheet)?
            .text("H25")?
            .as_deref(),
        Some(RETURNED_NOTE)
    );
    assert_ne!(
        returned_book
            .sheet(&images[0].sheet)?
            .text("H25")?
            .as_deref(),
        Some(RETURNED_NOTE)
    );
    let before_replay: ReviewState = http.read(&review_uri).await?;
    // 如果第一次成功的回执丢失，原样重试不能产生重复修订或复审记录。
    let replay: Revision = response_json(
        upload_return(http, &project, changed).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(replay, returned);
    assert_eq!(
        http.get(&download(3)).await?.status(),
        StatusCode::NOT_FOUND
    );
    let review: ReviewState = http.read(&review_uri).await?;
    assert_eq!(review, before_replay, "重试不能修改签审历史或门禁");
    let history = &review.history;
    assert_eq!(history.revisions, vec![revision, returned]);
    assert_eq!(history.audits.len(), 2);
    assert_eq!(history.diffs.len(), 1);
    for audit in &history.audits {
        assert!(!audit.findings.iter().any(|finding|
            matches!(&finding.target, FieldRef::Panel { id } if images.iter().any(|image| image.panel == *id))
        ), "正确的两张图不应进图位异常：{:?}", audit.findings);
    }
    let diff = history
        .diffs
        .iter()
        .find(|diff| diff.from == 1 && diff.to == 2)
        .ok_or("缺少回传差异")?;
    let return_page = saved
        .iter()
        .find(|page| page.sheet_name == images[1].sheet)
        .ok_or("缺少回传工序页")?;
    assert!(diff.changes.iter().any(|change|
        matches!(change, FileChange::Field { page_id, field: FieldRef::Text { section: TextSection::Notes, .. }, after, .. }
                 if page_id == &return_page.id && after.contains(RETURNED_NOTE))
    ), "{diff:?}");
    let stored: Vec<Page> = http.read(&format!("{project}/pages")).await?;
    assert_eq!(stored, saved, "回传的工作簿不能倒写工序配方");
    verify_history_after_rerender(
        http,
        &project,
        return_page,
        &images,
        (&b.occurrence_id, &a.occurrence_id),
        SignedHistory {
            original: &original,
            signature: &signature,
            receipt: &signed_receipt,
            audit: before_return.history.audits.first().ok_or("R1 缺少复审")?,
        },
    )
    .await?;
    eprintln!(
        "Excel-return and signed archive verified, total {:?}",
        started.elapsed()
    );
    Ok(())
}

struct SignedHistory<'a> {
    original: &'a [u8],
    signature: &'a Signature,
    receipt: &'a RevisionReceipt,
    audit: &'a AuditResult,
}

async fn verify_history_after_rerender(
    http: &Http,
    project: &str,
    page: &Page,
    old: &[ImageEvidence],
    (focus, context): (&str, &str),
    signed: SignedHistory<'_>,
) -> TestResult {
    let page_uri = format!("{project}/pages/{}", page.id);
    let job: RenderJob = http
        .post(
            &format!("{page_uri}/views"),
            json!({"purpose":"localAssembly", "intent":"换一个角度复核同一安装位", "slot":0,
               "side":"front", "direction":"isometric",
               "focus":[{"occurrence":focus}], "context":[context]}),
            StatusCode::ACCEPTED,
        )
        .await?;
    wait_render(http, &job.id).await?;

    let current: Page = http.read(&page_uri).await?;
    let [panel] = &current.panels[..] else {
        return Err("重新出图应替换同一个图位".into());
    };
    let png = http
        .get(&format!("{project}/files/{}", panel.image))
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let changed = ImageEvidence {
        code: old[1].code.clone(),
        part: old[1].part,
        sheet: current.sheet_name,
        panel: panel.id.clone(),
        sha256: sha256_hex(&png),
    };
    assert_ne!(
        changed.sha256, old[1].sha256,
        "须验证真实的新视图，不是再次取回相同图片"
    );

    let fresh: Revision = http
        .post(&format!("{project}/generate"), json!({}), StatusCode::OK)
        .await?;
    assert_eq!((fresh.number, fresh.parent), (3, Some(2)));
    let download = |r| format!("{project}/revisions/{r}/file");
    let fresh_bytes = workbook(http, &download(3)).await?;
    assert_eq!(sha256_hex(&fresh_bytes), fresh.file.sha256);
    assert_picture(&fresh_bytes, &old[0])?;
    assert_picture(&fresh_bytes, &changed)?;
    assert_eq!(
        BookView::open(&fresh_bytes)?
            .sheet(&changed.sheet)?
            .text("A5")?
            .as_deref(),
        Some("1、按工序图确认装配位置")
    );

    let damaged = edit_return_cell(&fresh_bytes, &changed.sheet, "A5", None)?;
    let draft: Revision = response_json(
        upload_return(http, project, damaged.clone()).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!((draft.number, draft.parent), (4, Some(3)));
    let draft_bytes = workbook(http, &download(4)).await?;
    assert_eq!(draft_bytes, damaged);
    assert_eq!(sha256_hex(&draft_bytes), draft.file.sha256);
    assert_picture(&draft_bytes, &old[0])?;
    assert_picture(&draft_bytes, &changed)?;
    assert_eq!(
        BookView::open(&draft_bytes)?
            .sheet(&changed.sheet)?
            .text("A5")?,
        None
    );

    let review: ReviewState = http.read(&format!("{project}/review")).await?;
    assert_eq!(review.history.signatures, vec![signed.signature.clone()]);
    assert_eq!(review.history.audits.first(), Some(signed.audit));
    assert!(
        review
            .gates
            .iter()
            .any(|gate| gate.revision == draft.number && gate.gate == SignGate::Draft)
    );
    assert!(review.history.audits.iter().any(|a| {
        a.revision == draft.number
            && a.verdict == Verdict::Draft
            && a.findings.iter().any(|f| {
                f.page_id.as_deref() == Some(page.id.as_str())
                    && f.id.ends_with(":draft:file-steps")
            })
    }));
    let error: ErrorBody = http
        .post(
            &format!("{project}/revisions/4/sign"),
            json!({"sha256": draft.file.sha256, "name": "返稿复核人", "role":"approver"}),
            StatusCode::CONFLICT,
        )
        .await?;
    assert!(error.error.contains("草稿"));
    assert_eq!(
        http.read::<ReviewState>(&format!("{project}/review"))
            .await?,
        review
    );

    let retained = workbook(http, &download(1)).await?;
    assert_eq!(retained, signed.original);
    assert_eq!(sha256_hex(&retained), signed.signature.sha256);
    for evidence in old {
        assert_picture(&retained, evidence)?;
    }
    let receipt: RevisionReceipt = http.read(&format!("{project}/revisions/1/receipt")).await?;
    assert_eq!(&receipt, signed.receipt);
    assert_eq!(workbook(http, &download(3)).await?, fresh_bytes);
    if let Some(out) = env::var_os("SOP_HISTORY_TEST_EXPORT").map(PathBuf::from) {
        fs::write(out.join("signed-r1.xlsx"), &retained)?;
        fs::write(out.join("rerendered-r3.xlsx"), &fresh_bytes)?;
        fs::write(out.join("draft-r4.xlsx"), &draft_bytes)?;
    }
    eprintln!("History: signed R1 exact, rerendered R3 exact, returned R4 remains draft");
    Ok(())
}

async fn exercise_reissue(
    http: &Http,
    project: &str,
    pages: [&Page; 2],
    images: [&ImageEvidence; 2],
    r1: &Revision,
    original: &[u8],
    focus: &str,
) -> TestResult {
    let history_url = format!("{project}/review");
    let download = |n| format!("{project}/revisions/{n}/file");
    let review: ReviewState = http.read(&history_url).await?;
    if review.gates[0].gate == SignGate::NeedsConfirmation {
        let _: Confirmation = http
            .post(
                &format!("{project}/revisions/1/confirm"),
                json!({"name": "合成验收复核人", "sha256": r1.file.sha256}),
                StatusCode::OK,
            )
            .await?;
    }
    let approval: Signature = http
        .post(
            &format!("{project}/revisions/1/sign"),
            json!({"name": APPROVER, "role": "approver", "sha256": r1.file.sha256}),
            StatusCode::OK,
        )
        .await?;
    assert_eq!((approval.revision, approval.role), (1, SignRole::Approver));
    assert_eq!(approval.sha256, r1.file.sha256);
    let approved: ReviewState = http.read(&history_url).await?;
    assert_eq!(approved.gates[0].gate, SignGate::Ready);
    assert_eq!(approved.history.signatures, vec![approval.clone()]);
    let signed: Project = http.read(project).await?;
    for op in &signed.route {
        assert_eq!(op.state, WorkState::Signed { revision: 1 });
    }

    // 工程师经原工序编辑入口修改步骤，再用真实内核重出同一 O4 图位。
    let edited = save_recipe(http, project, pages[1], 3, REISSUED_STEP).await?;
    assert_eq!(edited.steps, vec![REISSUED_STEP]);
    assert_eq!(edited.panels, pages[1].panels, "改步骤不应换图");
    let (revised_page, replacement) = render_figure(
        http,
        project,
        &edited,
        "PART-2",
        CadFigure {
            focus,
            side: Side::Front,
            context: &[],
        },
    )
    .await?;
    assert_eq!(replacement.panel, images[1].panel, "替图仍占原有图位");
    assert_ne!(replacement.sha256, images[1].sha256);
    assert_ne!(replacement.sha256, images[0].sha256);
    assert_eq!(revised_page.steps, vec![REISSUED_STEP]);
    let still_archived: ReviewState = http.read(&history_url).await?;
    assert_eq!(still_archived.history.revisions, vec![r1.clone()]);
    assert_eq!(still_archived.history.signatures, vec![approval.clone()]);
    assert_eq!(workbook(http, &download(1)).await?, original);

    let r2: Revision = http
        .post(&format!("{project}/generate"), json!({}), StatusCode::OK)
        .await?;
    assert_eq!(
        (r2.number, r2.parent, &r2.origin),
        (2, Some(1), &RevisionOrigin::Regenerated)
    );
    let reissued = workbook(http, &download(2)).await?;
    assert_eq!(sha256_hex(&reissued), r2.file.sha256);
    assert_ne!(r2.file.sha256, r1.file.sha256);
    for (book, second, expected) in [
        (original, images[1], INITIAL_STEP),
        (&reissued, &replacement, REISSUED_STEP),
    ] {
        assert_picture(book, images[0])?;
        assert_picture(book, second)?;
        let opened = BookView::open(book)?;
        assert_step(&opened, &images[0].sheet, INITIAL_STEP)?;
        assert_step(&opened, &second.sheet, expected)?;
    }

    let history: ReviewState = http.read(&history_url).await?;
    assert_eq!(history.history.revisions, vec![r1.clone(), r2.clone()]);
    assert_eq!(history.history.signatures, vec![approval.clone()]);
    assert_eq!(
        history.history.confirmations,
        approved.history.confirmations
    );
    assert_eq!(history.history.audits[0], approved.history.audits[0]);
    assert_eq!(history.gates[0], approved.gates[0]);
    assert_eq!(history.gates[1].gate, SignGate::NeedsConfirmation);
    let after_generation: Project = http.read(project).await?;
    assert!(
        after_generation
            .route
            .iter()
            .all(|op| !matches!(op.state, WorkState::Signed { .. }))
    );
    assert_eq!(workbook(http, &download(1)).await?, original);
    eprintln!(
        "R1 approved/unchanged; R2 new picture {}, workbook {}",
        replacement.sha256, r2.file.sha256
    );

    // 合法回传 R2 的备注改动，不替换当版用图，也不新的继承任何批准。
    let changed = edit_return_note(&reissued, &replacement.sheet)?;
    let r3: Revision = response_json(
        upload_return(http, project, changed.clone()).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!((r3.number, r3.parent), (3, Some(2)));
    let archived = workbook(http, &download(3)).await?;
    assert_eq!(archived, changed);
    assert_picture(&archived, images[0])?;
    assert_picture(&archived, &replacement)?;
    let opened = BookView::open(&archived)?;
    assert_step(&opened, &replacement.sheet, REISSUED_STEP)?;
    assert_eq!(
        opened.sheet(&replacement.sheet)?.text("H25")?.as_deref(),
        Some(RETURNED_NOTE)
    );

    let returned_history: ReviewState = http.read(&history_url).await?;
    assert_eq!(returned_history.history.revisions, vec![r1.clone(), r2, r3]);
    assert_eq!(returned_history.history.signatures, vec![approval]);
    assert_eq!(
        returned_history.history.confirmations,
        approved.history.confirmations
    );
    assert_eq!(workbook(http, &download(1)).await?, original);
    assert_eq!(workbook(http, &download(2)).await?, reissued);
    Ok(())
}

async fn save_recipe(
    http: &Http,
    project: &str,
    page: &Page,
    row: u32,
    step: &str,
) -> Result<Page, Box<dyn Error>> {
    http.post(
        &format!("{project}/pages/{}/recipe", page.id),
        json!({
            "by": "工程师", "basis": "合成验收时逐工序分料", "kind": "assembly", "hsf": false, "esd": false,
            "noNewMaterial": false, "steps": [step], "parameters": [], "materials": [{"kind": "bom", "bomRow": row, "quantity": {"kind": "count", "value": 1}, "basis": {"kind": "engineer", "reference": "工序明确选择"}}]
        }),
        StatusCode::OK,
    )
    .await
}

struct CadFigure<'a> {
    focus: &'a str,
    side: Side,
    context: &'a [&'a str],
}

async fn render_figure(
    http: &Http,
    project: &str,
    page: &Page,
    part: &'static str,
    figure: CadFigure<'_>,
) -> Result<(Page, ImageEvidence), Box<dyn Error>> {
    let before = Instant::now();
    let page_uri = format!("{project}/pages/{}", page.id);
    let job: RenderJob = http
        .post(
            &format!("{page_uri}/views"),
            json!({"purpose":"localAssembly", "intent":"核对明确选择的安装位", "slot":0, "side":figure.side,
                       "focus":[{"occurrence":figure.focus}], "context":figure.context}),
            StatusCode::ACCEPTED,
        )
        .await?;
    assert_eq!(format!("/api/projects/{}", job.project_id), project);
    assert_eq!(job.page_id, page.id);
    wait_render(http, &job.id).await?;

    let finished: Page = http.read(&page_uri).await?;
    let [panel] = finished.panels.as_slice() else {
        return Err("工序应只有一张已保存的图".into());
    };
    let edited_project: Project = http.read(project).await?;
    let actual = edited_project
        .views
        .iter()
        .find(|view| view.id == panel.view_id)
        .ok_or("没有已保存的图")?;
    let ViewSource::Cad { recipe } = &actual.source else {
        return Err("图未绑定真实 CAD 配方".into());
    };
    assert_eq!(recipe.side, figure.side);
    let selected = recipe
        .selectors
        .iter()
        .find(|selector| selector.role == SelectorRole::Focus)
        .ok_or("没有绑定焦点")?;
    assert_eq!(selected.occurrence_path, figure.focus);

    let mut png_url = http.origin.join(&format!("{project}/files/"))?;
    {
        let mut segments = png_url.path_segments_mut().map_err(|()| "无效文件 URL")?;
        segments.pop_if_empty();
        for segment in panel.image.split('/') {
            segments.push(segment);
        }
    }
    let png = http.get(png_url.path()).await?.error_for_status()?;
    assert_eq!(
        png.headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    let png = png.bytes().await?;
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let image = ImageEvidence {
        code: finished.header.operation_code.clone(),
        part,
        sheet: finished.sheet_name.clone(),
        panel: panel.id.clone(),
        sha256: sha256_hex(&png),
    };
    eprintln!(
        "{} render: {:?}, PNG {}",
        image.code,
        before.elapsed(),
        image.sha256
    );
    Ok((finished, image))
}

fn assert_step(book: &BookView, sheet: &str, expected: &str) -> TestResult {
    let displayed = book.sheet(sheet)?.text("A5")?.unwrap_or_default();
    assert_eq!(displayed, format!("1、{expected}"), "{sheet} A5");
    Ok(())
}

async fn upload_return(
    http: &Http,
    project: &str,
    bytes: Vec<u8>,
) -> Result<Response, Box<dyn Error>> {
    Ok(http
        .client
        .post(
            http.origin
                .join(&format!("{project}/revisions?fileName={RETURNED_NAME}"))?,
        )
        .header(header::ORIGIN, http.origin.origin().ascii_serialization())
        .header(header::CONTENT_TYPE, XLSX)
        .body(bytes)
        .send()
        .await?)
}

fn placement_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(base, _)| base)
}

async fn wait_import(http: &Http, base: &str) -> Result<FolderState, Box<dyn Error>> {
    let uri = format!("{base}/folder");
    for _ in 0..300 {
        let state: FolderState = http.read(&uri).await?;
        match &state.import {
            FolderImport::Imported { changed } if changed.is_empty() => return Ok(state),
            FolderImport::Running { .. } => sleep(Duration::from_millis(200)).await,
            other => return Err(format!("原件导入没有完成：{other:?}").into()),
        }
    }
    Err("等待 STEP 导入超过冒烟验收时限".into())
}

async fn wait_render(http: &Http, id: &str) -> TestResult {
    let url = format!("/api/renders/{id}");
    for _ in 0..300 {
        let job: RenderJob = http.read(&url).await?;
        match job.state {
            RenderJobState::Done { .. } => return Ok(()),
            RenderJobState::Running { .. } => sleep(Duration::from_millis(200)).await,
            RenderJobState::Failed { reason, .. } => {
                return Err(format!("真实出图失败：{reason}").into());
            }
        }
    }
    Err("等待真实出图超过冒烟验收时限".into())
}

async fn workbook(http: &Http, url: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let response = http.get(url).await?.error_for_status()?;
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some(XLSX)
    );
    let revision = url.rsplit('/').nth(1).ok_or("下载 URL 缺少修订号")?;
    assert!(
        response
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with(&format!(
                "attachment; filename=\"revision-{revision}.xlsx\""
            ))),
        "下载名必须与请求的历史修订一致"
    );
    Ok(response.bytes().await?.to_vec())
}

struct ImageEvidence {
    code: String,
    part: &'static str,
    sheet: String,
    panel: String,
    sha256: String,
}

fn assert_picture(bytes: &[u8], expected: &ImageEvidence) -> TestResult {
    let view = BookView::open(bytes)?;
    let sheet = view.sheet(&expected.sheet)?;
    assert_eq!(sheet.text("S1")?.as_deref(), Some(expected.code.as_str()));
    assert_eq!(sheet.text("B28")?.as_deref(), Some(expected.part));
    assert_eq!(
        sheet
            .shapes()
            .iter()
            .filter(|shape| shape.kind == ShapeKind::Picture)
            .count(),
        1,
        "同一工序不应混入别的版本或工序的图片"
    );
    let anchor = sheet
        .shape(&expected.panel)
        .and_then(|s| s.from)
        .ok_or("缺少本工序图位")?;
    assert_eq!((anchor.col, anchor.row), (14, 3), "内置 A3 图位 O4");
    let book = SourceBook::open(bytes)?;
    let package = book.package();
    let sheet = &book
        .sheets()
        .iter()
        .find(|s| s.name == expected.sheet)
        .ok_or("没有工作表")?
        .part;
    let drawing = parse_rels(&package.text(&rels_path(sheet))?)?
        .into_iter()
        .find(|rel| rel.kind() == "drawing" && !rel.external)
        .ok_or("缺少工作表绘图关系")?;
    let part = resolve_target(sheet, &drawing.target);
    let picture = Drawing::parse(&package.text(&part)?)?
        .anchors()?
        .into_iter()
        .find(|shape| shape.name == expected.panel)
        .ok_or("缺少精确的 PNG 锚点关系")?;
    let image = parse_rels(&package.text(&rels_path(&part))?)?
        .into_iter()
        .find(|rel| rel.kind() == "image" && !rel.external && picture.embeds.contains(&rel.id))
        .ok_or("缺少精确的图片关系")?;
    let png = package
        .get(&resolve_target(&part, &image.target))
        .ok_or("缺少内嵌图片")?;
    assert_eq!(
        sha256_hex(png),
        expected.sha256,
        "该工序图位内的图片字节必须等于 HTTP 下载的图"
    );
    Ok(())
}

fn edit_return_note(bytes: &[u8], sheet_name: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    edit_return_cell(bytes, sheet_name, "H25", Some(RETURNED_NOTE))
}

fn edit_return_cell(
    bytes: &[u8],
    sheet_name: &str,
    cell: &str,
    text: Option<&str>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let book = SourceBook::open(bytes)?;
    let sheet = book
        .sheets()
        .iter()
        .find(|s| s.name == sheet_name)
        .ok_or("没有工作表")?;
    let mut package = book.package().clone();
    let mut xml = book.sheet_xml(sheet_name)?;
    let at = CellRef::parse(cell)?;
    let style = xml.style(at);
    if let Some(text) = text {
        xml.set_text(at, style, text);
    } else {
        xml.clear(at, style);
    }
    package.set(&sheet.part, xml.to_xml().into_bytes());
    Ok(package.to_bytes()?)
}
