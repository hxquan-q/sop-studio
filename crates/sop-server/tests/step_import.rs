//! 文件夹导入的 STEP 作业通过真实 REST 和 MCP 测试；协议失败替身不模拟几何。
#![cfg(unix)]

#[allow(dead_code, reason = "这里只使用合成原件")]
mod sample;

use std::error::Error;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use sop_model::{ChatMode, ModelRef, UserMessage};
use sop_server::{AppState, SeatRole, TOKEN_HEADER};
use sop_store::Store;
use tempfile::TempDir;
use tower::ServiceExt;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

async fn request(
    app: &Router,
    method: Method,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> Result<(StatusCode, Value)> {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1");
    if let Some(token) = token {
        req = req.header(TOKEN_HEADER, token);
    }
    let body = if let Some(body) = body {
        req = req.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&body)?)
    } else {
        Body::empty()
    };
    let res = app.clone().oneshot(req.body(body)?).await?;
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 1024 * 1024).await?;
    Ok((status, serde_json::from_slice(&bytes)?))
}

fn executable(path: &Path, script: &str) -> Result {
    fs::write(path, script)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

struct Rig {
    app: Router,
    id: String,
    seat: String,
    token: String,
}

impl Rig {
    async fn open(dir: &TempDir, script: &str, step: &[u8]) -> Result<Self> {
        let source = dir.path().join("project");
        fs::create_dir(&source)?;
        fs::write(source.join("route.csv"), sample::ROUTE)?;
        fs::write(source.join("bom.xlsx"), sample::bom_xlsx()?)?;
        fs::write(source.join("assembly.step"), step)?;
        let engine = dir.path().join("engine-fixture");
        executable(&engine, script)?;
        let db = dir.path().join("db");
        let state = AppState::new(Store::open(&db)?, None, Some(engine))?;
        let app = state.router();
        let (status, opened) = request(
            &app,
            Method::POST,
            "/api/folders/open",
            Some(json!({"path":source})),
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        let id = opened["id"].as_str().ok_or("project ID")?.to_owned();
        let mut store = Store::open(db)?;
        let model = ModelRef {
            provider_id: "test".into(),
            model: "synthetic".into(),
        };
        let mode = ChatMode::Dispatch;
        let conversation =
            store.create_conversation("STEP 导入检查", Some(&id), mode, model.clone())?;
        store.start_turn(
            &conversation.id,
            UserMessage {
                text: "查看导入状态".into(),
                mentions: vec![],
                focus: None,
                attachments: vec![],
            },
            mode,
            model,
        )?;
        let token = state.open_seat(&conversation.id, "main", SeatRole::Main)?;
        Ok(Self {
            app,
            id,
            seat: format!("/mcp/{}/main", conversation.id),
            token,
        })
    }

    async fn folder(&self) -> Result<Value> {
        let (status, folder) = request(
            &self.app,
            Method::GET,
            &format!("/api/projects/{}/folder", self.id),
            None,
            None,
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        Ok(folder)
    }

    async fn finish(&self, job: &str) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let (status, res) = request(
                    &self.app,
                    Method::GET,
                    &format!("/api/imports/{job}"),
                    None,
                    None,
                )
                .await?;
                assert_eq!(status, StatusCode::OK);
                if res["state"]["kind"] != "running" {
                    return Ok(res);
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await?
    }

    async fn mcp_files(&self) -> Result<Value> {
        let (status, result) = request(
            &self.app,
            Method::POST,
            &self.seat,
            Some(json!({
                "jsonrpc":"2.0", "id":1, "method":"tools/call",
                "params":{"name":"files","arguments":{}}
            })),
            Some(&self.token),
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(result["result"]["isError"], true, "{result}");
        let body = result["result"]["content"][0]["text"]
            .as_str()
            .ok_or("MCP files content")?;
        Ok(serde_json::from_str(body)?)
    }
}

fn bom_with_revision(revision: &str) -> Result<Vec<u8>> {
    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    let mut input = ZipArchive::new(Cursor::new(sample::bom_xlsx()?))?;
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for index in 0..input.len() {
        let mut entry = input.by_index(index)?;
        let mut xml = String::new();
        entry.read_to_string(&mut xml)?;
        let name = entry.name()?;
        let (end, addition) = match name.as_ref() {
            "[Content_Types].xml" => (
                "</Types>",
                r#"<Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
            ),
            "xl/workbook.xml" => (
                "</sheets>",
                r#"<sheet name="封面" sheetId="2" r:id="rId2"/>"#,
            ),
            "xl/_rels/workbook.xml.rels" => (
                "</Relationships>",
                r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>"#,
            ),
            _ => ("", ""),
        };
        if let Some(pos) = xml.rfind(end) {
            xml.insert_str(pos, addition);
        }
        output.start_file(name, options)?;
        output.write_all(xml.as_bytes())?;
    }
    output.start_file("xl/worksheets/sheet2.xml", options)?;
    write!(
        output,
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>修订号</t></is></c><c r="B1" t="inlineStr"><is><t>{revision}</t></is></c></row></sheetData></worksheet>"#
    )?;
    Ok(output.finish()?.into_inner())
}

const STUB_STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\nEND-ISO-10303-21;\n";
const SENTINEL: &str = "fixture-stderr-private-token";

#[tokio::test]
async fn step_failure_has_the_same_sanitized_diagnostic_in_rest_folder_and_mcp() -> Result {
    for (suffix, code) in [
        (
            "printf '%s' '/inside/cli fixture-stderr-private-token' >&2; exit 7",
            "engineExited",
        ),
        ("exit 0", "missingResult"),
        (
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -n "$id" ] || continue
  case "$line" in
    *'"name":"version"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"structuredContent":{"version":"%s"}}}\n' "$id" "$version" ;;
    *'"name":"open"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"isError":true,"content":[{"type":"text","text":"fixture-stderr-private-token"}]}}\n' "$id" ;;
    *) printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
  esac
done"#,
            "requestRejected",
        ),
    ] {
        let dir = TempDir::new()?;
        let script = format!(
            "#!/bin/sh\nset -eu\nversion='{}'\nif [ \"$1\" = --version ]; then printf 'solidcraft-cli %s\\n' \"$version\"; exit 0; fi\n{suffix}\n",
            sop_render::solidcraft_pin()?.version
        );
        let rig = Rig::open(&dir, &script, STUB_STEP).await?;
        let first = rig.folder().await?;
        let job = first["import"]["jobId"].as_str().ok_or("missing job")?;
        let done = rig.finish(job).await?;
        let job_state = &done["state"];
        let folder = rig.folder().await?;
        let mcp = rig.mcp_files().await?;
        for view in [job_state, &folder["import"], &mcp["import"]] {
            assert_eq!(view["kind"], "failed", "{view}");
            let rendered = view.to_string();
            assert!(
                !rendered.contains(SENTINEL),
                "引擎原文泄露到应用或 MCP：{rendered}"
            );
            assert!(!rendered.contains("engine-fixture"));
            assert!(!rendered.contains("/inside/cli"));
            assert!(!rendered.contains("内存不足"));
            assert_eq!(view["diagnostic"]["stage"], "readStepAssembly");
            assert_eq!(view["diagnostic"]["code"], code);
            assert_eq!(
                view["diagnostic"]["exitCode"],
                if code == "engineExited" {
                    json!(7)
                } else {
                    Value::Null
                }
            );
            assert!(
                view["diagnostic"]["nextAction"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            );
            assert_eq!(view["reason"], job_state["reason"]);
            assert_eq!(view["diagnostic"], job_state["diagnostic"]);
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "需要固定版本的本机 SolidCraft 和已核对的公开双圆柱 STEP"]
async fn explicit_retry_rebuilds_invalid_cache_from_existing_public_step() -> Result {
    use std::path::PathBuf;

    let dir = TempDir::new()?;
    let step = PathBuf::from(
        std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("set SOP_TEST_CYLINDER_TWICE")?,
    )
    .canonicalize()?;
    let engine = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("set SOLIDCRAFT_EXE")?)
        .canonicalize()?;
    let fingerprint = "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870";
    assert_eq!(sop_ingest::file_sha256(&step)?, fingerprint);
    let version = sop_ingest::SolidCraft::new(&engine).version()?;
    fs::write(
        dir.path().join("actual-executable"),
        format!("{}\n", engine.display()),
    )?;
    let rig = Rig::open(
        &dir,
        r#"#!/bin/sh
set -eu
here=${0%/*}
IFS= read -r native < "$here/actual-executable"
if [ "$1" = --version ]; then exec "$native" "$@"; fi
printf '%s\n' "$1" >> "$here/invocations"
if [ -f "$here/engine-recovered" ]; then exec "$native" "$@"; fi
exit 7
"#,
        &fs::read(&step)?,
    )
    .await?;
    let store = Store::open(dir.path().join("db"))?;
    let cache = store.solidcraft_cache().join(&version);
    fs::create_dir_all(&cache)?;
    let cache = cache.join(format!("{fingerprint}.json"));
    fs::write(&cache, b"{}")?;
    let input = dir.path().join("project");
    let bom = input.join("bom.xlsx");
    fs::write(&bom, bom_with_revision("BOM-R7")?)?;
    let bom_hash = sop_ingest::file_sha256(&bom)?;
    let ingest = format!("/api/projects/{}/ingest", rig.id);
    let read_ingest = || request(&rig.app, Method::GET, &ingest, None, None);
    let original = || -> Result<Vec<(String, String)>> {
        ["assembly.step", "bom.xlsx", "route.csv"]
            .into_iter()
            .map(|file| Ok((file.to_owned(), sop_ingest::file_sha256(&input.join(file))?)))
            .collect()
    };
    let original_fingerprints = original()?;
    let attempts = || {
        fs::read_to_string(dir.path().join("invocations"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    let initial = rig.folder().await?;
    let initial_job = initial["import"]["jobId"].as_str().ok_or("initial job")?;
    let failed = rig.finish(initial_job).await?;
    assert_eq!(failed["state"]["diagnostic"]["code"], "invalidCache");
    assert_eq!(attempts(), 0);
    assert_eq!(
        rig.folder().await?["import"]["diagnostic"]["code"],
        "invalidCache"
    );
    assert_eq!(attempts(), 0, "后台读取不应自动修缓存");
    let folder_import = format!("/api/projects/{}/folder/import", rig.id);
    let retry = || request(&rig.app, Method::POST, &folder_import, None, None);
    let (status, started) = retry().await?;
    assert_eq!(status, StatusCode::OK);
    let first_retry = started["import"]["jobId"]
        .as_str()
        .ok_or("explicit retry job")?;
    assert_ne!(initial_job, first_retry);
    assert_eq!(
        rig.finish(first_retry).await?["state"]["diagnostic"]["code"],
        "engineExited"
    );
    assert_eq!(attempts(), 1);
    assert_eq!(fs::read(&cache)?, b"{}", "失败不删除旧缓存或写进空结果");
    assert!(store.project(&rig.id)?.route.is_empty());
    assert!(store.pages(&rig.id)?.is_empty());
    assert!(store.ingest_record(&rig.id).is_err(), "不能把失败当已导入");
    assert_eq!(read_ingest().await?.0, StatusCode::NOT_FOUND);

    fs::write(dir.path().join("engine-recovered"), [])?;
    let (status, started) = retry().await?;
    assert_eq!(status, StatusCode::OK);
    let recovered_job = started["import"]["jobId"].as_str().ok_or("recovered job")?;
    assert_ne!(first_retry, recovered_job);
    assert_eq!(rig.finish(recovered_job).await?["state"]["kind"], "done");
    assert_eq!(rig.folder().await?["import"]["kind"], "imported");
    assert_eq!(rig.mcp_files().await?["import"]["kind"], "imported");
    assert_eq!(attempts(), 2, "只运行两次显式重试的装配解析");
    assert_eq!(original()?, original_fingerprints);
    let occurrences = sop_ingest::read_occurrences(&fs::read(&cache)?)?;
    assert_eq!(occurrences.len(), 3, "一层装配与两个子件");
    let mut parts: Vec<&str> = occurrences
        .iter()
        .filter(|part| !part.bodies.is_empty())
        .map(|part| part.occurrence_id.as_str())
        .collect();
    parts.sort_unstable();
    assert_eq!(parts, ["2/4", "2/5"]);
    let (status, report) = read_ingest().await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        report["bomSource"],
        json!({
            "path": "bom.xlsx",
            "sha256": bom_hash,
            "declarations": { "revision": { "value": "BOM-R7", "sheet": "封面", "cell": "B1" } }
        })
    );
    assert!(report.get("referenceAssessment").is_none());
    assert_ne!(store.project(&rig.id)?.revision, "BOM-R7");
    let archived = store.ingest_record(&rig.id)?;
    assert_eq!(archived.sources.len(), 3);
    let archived_bom = archived
        .sources
        .iter()
        .find(|source| source.path == "sources/bom.xlsx")
        .ok_or("归档 BOM")?;
    assert_eq!(archived_bom.sha256, bom_hash);
    let path = store.project_file(&rig.id, &archived_bom.path)?;
    assert_eq!(fs::read(path)?, fs::read(&bom)?);
    assert_eq!(store.pages(&rig.id)?.len(), 2);
    let (archived_path, source) = store.step_source(&rig.id)?;
    assert_eq!(source.sha256, fingerprint);
    assert_eq!(fs::read(archived_path)?, fs::read(step)?);
    fs::write(&bom, bom_with_revision("BOM-R8")?)?;
    assert_eq!(
        rig.folder().await?["import"]["changed"],
        json!(["bom.xlsx"])
    );
    assert_eq!(read_ingest().await?.1["bomSource"], report["bomSource"]);
    assert_eq!(retry().await?.0, StatusCode::CONFLICT);
    assert_eq!(attempts(), 2);
    Ok(())
}

#[tokio::test]
async fn waiting_step_reports_only_observed_stage_and_elapsed_time() -> Result {
    let dir = TempDir::new()?;
    let rig = Rig::open(
        &dir,
        &r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then printf 'solidcraft-cli __VERSION__\n'; exit 0; fi
here=${0%/*}
printf '%s\n' "$1" >> "$here/invocations"
touch "$here/engine-reading"
count=0
while [ ! -f "$here/engine-release" ] && [ "$count" -lt 120 ]; do
  sleep 0.05
  count=$((count+1))
done
exit 0
"#
        .replace("__VERSION__", sop_render::solidcraft_pin()?.version),
        STUB_STEP,
    )
    .await?;
    let folder = rig.folder().await?;
    let job = folder["import"]["jobId"].as_str().ok_or("initial job")?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !dir.path().join("engine-reading").exists() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await?;
    let job_path = format!("/api/imports/{job}");
    let read_job = || request(&rig.app, Method::GET, &job_path, None, None);
    let (status, first) = read_job().await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["state"]["kind"], "running");
    assert_eq!(first["state"]["stage"], "读取 STEP 装配");
    assert_eq!(first["state"]["progress"]["phase"], "readStepAssembly");
    let first_elapsed = first["state"]["progress"]["phaseElapsedSeconds"]
        .as_u64()
        .ok_or("phase elapsed time")?;

    tokio::time::sleep(Duration::from_millis(1120)).await;
    let (status, after) = read_job().await?;
    assert_eq!(status, StatusCode::OK);
    let (status, list) = request(&rig.app, Method::GET, "/api/imports", None, None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().ok_or("job list")?.len(), 1, "{list}");
    let folder = rig.folder().await?;
    let agent = rig.mcp_files().await?;
    for view in [
        &after["state"],
        &list[0]["state"],
        &folder["import"],
        &agent["import"],
    ] {
        assert_eq!(view["kind"], "running", "{view}");
        assert_eq!(view["stage"], "读取 STEP 装配");
        let progress = &view["progress"];
        assert_eq!(progress["phase"], "readStepAssembly");
        let elapsed = progress["elapsedSeconds"]
            .as_u64()
            .ok_or("job elapsed time")?;
        let phase_elapsed = progress["phaseElapsedSeconds"]
            .as_u64()
            .ok_or("phase elapsed time")?;
        assert!(
            elapsed >= phase_elapsed && phase_elapsed > first_elapsed,
            "{view}"
        );
        assert_eq!(progress.as_object().ok_or("progress")?.len(), 3);
        assert!(view.get("diagnostic").is_none());
    }
    assert_eq!(folder["import"]["jobId"], job);
    assert_eq!(agent["import"]["jobId"], job);
    let (status, revisit) = request(
        &rig.app,
        Method::POST,
        &format!("/api/projects/{}/folder/import", rig.id),
        None,
        None,
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revisit["import"]["jobId"], job, "读取未结果时不能重复排队");
    let store = Store::open(dir.path().join("db"))?;
    assert!(store.pages(&rig.id)?.is_empty());
    assert!(store.ingest_record(&rig.id).is_err());
    fs::write(dir.path().join("engine-release"), [])?;
    let end = rig.finish(job).await?;
    assert_eq!(end["state"]["kind"], "failed");
    assert_eq!(end["state"]["diagnostic"]["code"], "missingResult");
    assert!(end["state"].get("progress").is_none());
    assert_eq!(fs::read_to_string(dir.path().join("invocations"))?, "mcp\n");
    Ok(())
}

#[tokio::test]
async fn archived_bom_must_match_reported_source_digest() -> Result {
    let dir = TempDir::new()?;
    let rig = Rig::open(&dir, "#!/bin/sh\nexit 1\n", STUB_STEP).await?;
    let input = dir.path().join("project");
    let route = input.join("route.csv");
    let bom = input.join("bom.xlsx");
    let assembly = serde_json::to_vec(&sample::assembly())?;
    let draft = sop_ingest::import_project(
        sop_ingest::ProjectMeta {
            id: rig.id.clone(),
            name: "合成装配".into(),
            model: String::new(),
            revision: String::new(),
        },
        &route,
        &bom,
        &assembly,
        &[],
    )?;
    let mut store = Store::open(dir.path().join("db"))?;
    let wrong_bom = sop_model::ImportWorkbookEvidence {
        path: "bom.xlsx".into(),
        sha256: sop_ingest::file_sha256(&route)?,
        declarations: sop_model::WorkbookDeclarations::default(),
    };
    let result = store.import_into_with_workbook_evidence(
        &rig.id,
        draft,
        &[sop_store::SourceFile {
            name: "bom.xlsx",
            path: &bom,
        }],
        None,
        None,
        sop_store::WorkbookImportEvidence {
            bom_source: Some(wrong_bom),
            reference_assessment: None,
        },
    );
    assert!(matches!(result, Err(sop_store::StoreError::Integrity(_))));
    assert!(!store.project_file(&rig.id, "sources/bom.xlsx")?.exists());
    assert!(store.ingest_record(&rig.id).is_err());
    assert!(store.pages(&rig.id)?.is_empty());
    Ok(())
}
