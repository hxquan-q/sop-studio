use super::*;
use sop_model::{FileRole, SourceKind};
use std::io::Write;

use sop_ingest::REFERENCE_ROUTE_DRAFT as DRAFT;

const CONFIRM: &str = "按目录起草并导入";
const DECLINE: &str = "不用，我另给工艺路线";

enum Confirmation {
    Confirmed,
    Pending(String),
    Missing,
}

/// 起草前要工程师在对话里点过 Studio 发的确认卡；卡片第一项的出处绑定参考原件和摘要，
/// Agent 自己写的问题和答复都不算。
fn confirmation(events: &[ChatEvent], source: &Source) -> Confirmation {
    let latest = events.iter().rev().find_map(|event| match &event.body {
        EventBody::Ask {
            question_id,
            options,
            ..
        } if event.actor == Actor::Studio
            && options.first().is_some_and(|option| {
                option.label == CONFIRM && option.sources.as_slice() == std::slice::from_ref(source)
            }) =>
        {
            Some((question_id.as_str(), event.seq))
        }
        _ => None,
    });
    let Some((question, asked_at)) = latest else {
        return Confirmation::Missing;
    };
    let answer = events.iter().find_map(|event| match &event.body {
        EventBody::Answer {
            question_id,
            answer,
        } if question_id == question
            && event.seq > asked_at
            && matches!(event.actor, Actor::Engineer { .. }) =>
        {
            Some(answer)
        }
        _ => None,
    });
    match answer {
        None => Confirmation::Pending(question.to_owned()),
        Some(AnswerChoice::Choice { index: 0 }) => Confirmation::Confirmed,
        Some(_) => Confirmation::Missing,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    path: String,
    sha256: Option<String>,
}

pub(super) async fn handle(
    state: &AppState,
    ctx: &Ctx,
    args: Value,
    start: bool,
) -> ApiResult<Output> {
    let req: Request = parse(args)?;
    if start {
        ctx.may_write()?;
    }
    let pid = ctx.project()?.to_owned();
    let folder = folders::folder_state(state, &pid, Trigger::Never).await?;
    let file = folder
        .files
        .iter()
        .find(|f| f.path == req.path)
        .ok_or_else(|| {
            ApiError::bad_request("参考原件未列在当前项目，使用 files 核对路径后重试")
        })?;
    if file.path == DRAFT
        || file.path.starts_with(&format!("{}/", folder.output_dir))
        || file.recognized.iter().any(|role| {
            matches!(
                role,
                FileRole::Revision | FileRole::Bom | FileRole::Step | FileRole::Assembly
            )
        })
        || file
            .assigned
            .is_some_and(|role| role != FileRole::FinishedSop)
    {
        return Err(ApiError::bad_request("请选择项目中的参考原件"));
    }
    if start
        && (folder.truncated
            || folder.files.iter().any(|f| {
                f.path != DRAFT
                    && f.path != req.path
                    && f.assigned.map_or_else(
                        || {
                            f.recognized
                                .iter()
                                .any(|r| matches!(r, FileRole::Route | FileRole::FinishedSop))
                        },
                        |r| matches!(r, FileRole::Route | FileRole::FinishedSop),
                    )
            }))
    {
        return Err(ApiError::bad_request(
            "项目未列全、已有独立路线或另有参考原件，请用 files 核对",
        ));
    }
    let root = PathBuf::from(folder.folder);
    let open = ctx.clone();
    let path = req.path;
    let source_root = root.clone();
    let source_path = path.clone();
    let (digest, directory) =
        tokio::task::spawn_blocking(move || read_snapshot(&source_root, &source_path))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))??;
    if !start {
        return Ok(Output::json(json!({
            "path":path, "sha256":digest, "sheet":directory.sheet,
            "count":directory.operations.len(), "operations":directory.operations
        })));
    }
    if req.sha256.as_ref() != Some(&digest) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "原件摘要与预览不符，请重新 inspect_reference_route",
        ));
    }
    let count = directory.operations.len();
    let bytes = directory
        .draft_csv(&path, &digest)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let first = directory
        .operations
        .first()
        .map_or("", |op| op.code.as_str());
    let last = directory
        .operations
        .last()
        .map_or("", |op| op.code.as_str());
    let prompt = format!(
        "按「{path}」的「{}」起草 {count} 道工序（{first}–{last}）的工艺路线并导入？只取工序号、名称和顺序。",
        directory.sheet,
    );
    let source = Source {
        kind: SourceKind::ControlledSop,
        reference: format!("{path}「{}」", directory.sheet),
        note: Some(format!("SHA256 {digest}")),
    };
    let project = pid.clone();
    let asked = with_store(state, move |s| {
        open.still_open(s)?;
        if s.project_folder(&project)? != root
            || sop_store::listed_file_sha256(&root, &path)? != digest
        {
            return Err(StoreError::Conflict(
                "项目或参考文件已变化，请重新预览".into(),
            ));
        }
        let snapshot = s.folder_snapshot(&project)?;
        let dest = root.join(DRAFT);
        let exists = dest.try_exists().map_err(|source| StoreError::Io {
            path: DRAFT.into(),
            source,
        })?;
        if exists && sop_store::listed_file_sha256(&root, DRAFT)? != sop_store::sha256_hex(&bytes) {
            return Err(StoreError::Conflict(format!(
                "已有不同内容的 {DRAFT}，请工程师核对"
            )));
        }
        if snapshot.imported {
            return if exists {
                Ok(None)
            } else {
                Err(StoreError::Conflict("项目已完成导入".into()))
            };
        }
        let events = s.events(&open.cid, 0)?;
        match confirmation(&events, &source) {
            Confirmation::Confirmed => {}
            Confirmation::Pending(question_id) => return Ok(Some(question_id)),
            Confirmation::Missing => {
                let asked = events
                    .iter()
                    .filter(|e| matches!(e.body, EventBody::Ask { .. }))
                    .count();
                let question_id = format!("q{}", asked + 1);
                s.append_event(
                    &open.cid,
                    Some(&open.turn_id),
                    &Actor::Studio,
                    EventBody::Ask {
                        question_id: question_id.clone(),
                        prompt,
                        options: vec![
                            AskOption {
                                label: CONFIRM.into(),
                                sources: vec![source],
                            },
                            AskOption {
                                label: DECLINE.into(),
                                sources: Vec::new(),
                            },
                        ],
                        findings: Vec::new(),
                        cad_selection: None,
                    },
                )?;
                return Ok(Some(question_id));
            }
        }
        if !exists {
            let io = |source| StoreError::Io {
                path: DRAFT.into(),
                source,
            };
            let mut staged = tempfile::NamedTempFile::new_in(&root).map_err(io)?;
            staged.write_all(&bytes).map_err(io)?;
            staged.persist_noclobber(dest).map_err(|e| io(e.error))?;
        }
        s.assign_checked_file_role(
            &project,
            &open.actor,
            &root,
            &path,
            Some((FileRole::FinishedSop, digest)),
        )?;
        Ok(None)
    })
    .await?;
    if let Some(question_id) = asked {
        return Ok(Output::json(json!({
            "questionId": question_id,
            "count": count,
            "note": "已请工程师在对话里确认按目录起草。现在结束这一轮；工程师确认后会作为下一条消息发来，再用同样的 path 和 sha256 调用一次。",
        })));
    }
    let folder = folders::folder_state(state, &pid, Trigger::Auto).await?;
    Ok(Output::json(
        json!({"draft":DRAFT,"count":count,"import":folder.import}),
    ))
}

fn read_snapshot(
    root: &FsPath,
    path: &str,
) -> sop_store::Result<(String, sop_ingest::ReferenceDirectory)> {
    sop_store::require_listed(root, path)?;
    let io = |source| StoreError::Io {
        path: path.into(),
        source,
    };
    let snapshot = tempfile::NamedTempFile::new().map_err(io)?;
    std::fs::copy(root.join(path), snapshot.path()).map_err(io)?;
    let invalid = |e: sop_ingest::IngestError| {
        StoreError::Invalid(format!(
            "参考文件「{path}」：{}",
            e.to_string()
                .replace(&snapshot.path().display().to_string(), path)
        ))
    };
    let digest = sop_ingest::file_sha256(snapshot.path()).map_err(invalid)?;
    let directory = sop_ingest::reference_directory(snapshot.path()).map_err(invalid)?;
    Ok((digest, directory))
}
