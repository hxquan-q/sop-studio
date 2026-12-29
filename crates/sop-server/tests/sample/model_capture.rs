//! 只读专用 Studio 中的公开样件。服务地址不接受 URL，也不读取对话或模型配置。
use crate::{
    model_acceptance::{STEP_SHA, check},
    sample,
};
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::de::DeserializeOwned;
use sop_model::{
    Actor, FieldRef, Page, PageWrite, Project, ReviewState, SourceKind, TextSection, WriteState,
};
use sop_server::{RenderJob, RenderJobState};
use sop_store::{IngestRecord, sha256_hex};
use std::{fs, path::Path, time::Duration};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Local {
    client: Client,
    port: u16,
}

impl Local {
    async fn bytes(&self, path: &str) -> Result<Vec<u8>> {
        let mut response = self
            .client
            .get(format!("http://127.0.0.1:{}/api/{path}", self.port))
            .send()
            .await
            .map_err(|_| "本机 Studio 不可用")?;
        if response.status() != StatusCode::OK {
            return Err("读取本机项目证据失败".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "本机证据不完整")? {
            if bytes.len() + chunk.len() > 32 * 1024 * 1024 {
                return Err("证据超出公开样件大小上限".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        serde_json::from_slice(&self.bytes(path).await?).map_err(|_| "本机证据格式不符".into())
    }
}

pub(super) async fn collect(port: u16, pid: &str, dir: &Path) -> Result {
    if port == 0
        || pid.is_empty()
        || !pid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("仅接受本机 Studio 的端口和项目 ID".into());
    }
    if dir.try_exists()? {
        return Err("须使用全新的证据目录".into());
    }
    let local = Local {
        client: Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?,
        port,
    };
    let root = format!("projects/{pid}");
    let ingest: IngestRecord = local.read(&format!("{root}/ingest")).await?;
    let bom = sample::bom_xlsx_with_drawing(Some("cylinder_twice"))?;
    let expected = [
        STEP_SHA.to_owned(),
        sha256_hex(&bom),
        sha256_hex(sample::ROUTE.as_bytes()),
    ];
    if ingest.sources.len() != expected.len()
        || !expected
            .iter()
            .all(|hash| ingest.sources.iter().any(|s| s.sha256 == *hash))
    {
        return Err("项目原件不是指定的公开 STEP、合成 BOM 和路线".into());
    }
    let review_uri = format!("{root}/review");
    let before: ReviewState = local.read(&review_uri).await?;
    let mut project: Project = local.read(&root).await?;
    if project.id != pid {
        return Err("项目不匹配".into());
    }
    project.folder = None;
    let pages: Vec<Page> = local.read(&format!("{root}/pages")).await?;
    let page = pages
        .iter()
        .find(|p| p.id == "A01" && p.header.operation_code == "A01")
        .ok_or("缺少 A01")?;
    let ([panel], [step]) = (page.panels.as_slice(), page.steps.as_slice()) else {
        return Err("A01 需一张图和一句步骤".into());
    };
    let digest = panel.archived_image_digest().ok_or("不是归档 PNG")?;
    let jobs: Vec<RenderJob> = local.read(&format!("renders?projectId={pid}")).await?;
    if jobs.len() != 1
        || !jobs.iter().all(|job| {
            job.project_id == pid
                && job.page_id.as_deref() == Some(page.id.as_str())
                && matches!(job.state, RenderJobState::Done { .. })
        })
    {
        return Err("须在同次服务中恰好完成一个 A01 出图作业".into());
    }
    let writes: Vec<PageWrite> = local.read(&format!("{root}/pages/A01/drafts")).await?;
    let mut drafts = writes.iter().filter(|w| {
        w.project_id == pid
            && w.page_id == page.id
            && w.state == WriteState::Draft
            && matches!(w.actor, Actor::Agent { .. } | Actor::SubAgent { .. })
    });
    let step_sha = format!("SHA-256 {STEP_SHA}");
    if !drafts.clone().any(|w| {
        matches!(
            w.target,
            FieldRef::Text {
                section: TextSection::Steps,
                index: Some(0) | None
            }
        ) && &w.after == step
    }) || !drafts.any(|w| {
        matches!(&w.target, FieldRef::Panel { id } if *id == panel.id)
            && w.after == panel.image
            && w.sources.iter().any(|s| {
                s.kind == SourceKind::Cad
                    && s.note.as_ref() == Some(&step_sha)
                    && ingest
                        .sources
                        .iter()
                        .any(|file| file.path == s.reference && file.sha256 == STEP_SHA)
            })
    }) {
        return Err("缺少 Agent 写入的步骤或引用公开 STEP 的配图草稿".into());
    }
    let png = local
        .bytes(&format!("{root}/files/{}", panel.image))
        .await?;
    if !sha256_hex(&png).starts_with(digest) {
        return Err("图片归档摘要不符".into());
    }
    let xlsx = local.bytes(&format!("{root}/revisions/1/file")).await?;
    let receipt = local.read(&format!("{root}/revisions/1/receipt")).await?;
    let review: ReviewState = local.read(&review_uri).await?;
    if before != review {
        return Err("采集期间复审状态已变化".into());
    }
    check(&project, &pages, &review, &receipt, &xlsx, &png)
        .map_err(|_| "未通过公开样件的当版 R1、图稿或草稿核验")?;
    fs::create_dir(dir)?;
    for (name, bytes) in [
        ("project.json", serde_json::to_vec(&project)?),
        ("pages.json", serde_json::to_vec(&pages)?),
        ("review.json", serde_json::to_vec(&review)?),
        ("receipt.json", serde_json::to_vec(&receipt)?),
        ("r1.xlsx", xlsx),
        ("figure.png", png),
    ] {
        fs::write(dir.join(name), bytes)?;
    }
    Ok(())
}
