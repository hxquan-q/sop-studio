//! 离线准备公开夹具，核对模型验收的运行摘要和导出。不启动应用或连接模型。

#[path = "sample/model_acceptance.rs"]
mod model_acceptance;
#[path = "sample/model_diagnostics.rs"]
mod model_diagnostics;
#[allow(dead_code, reason = "这里只复用合成 BOM")]
mod sample;

use model_acceptance::{STEP_SHA, check};
use serde::de::DeserializeOwned;
use sop_model::Page;
use sop_store::sha256_hex;
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn path(key: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(
        env::var_os(key).ok_or_else(|| format!("缺少 {key}"))?,
    ))
}

#[test]
#[ignore = "离线准备示例；需要 SOP_PUBLIC_STEP 和尚未存在的 SOP_MODEL_ACCEPTANCE_INPUTS"]
fn prepare_public_inputs() -> Result {
    let step = fs::read(path("SOP_PUBLIC_STEP")?)?;
    assert_eq!(sha256_hex(&step), STEP_SHA, "不是钉定的公开 STEP");
    let bom = sample::bom_xlsx_with_drawing(Some("cylinder_twice"))?;
    let dir = path("SOP_MODEL_ACCEPTANCE_INPUTS")?;
    fs::create_dir(&dir)?;
    fs::write(dir.join("assembly.step"), step)?;
    fs::write(dir.join("bom.xlsx"), bom)?;
    fs::write(dir.join("route.csv"), sample::ROUTE)?;
    Ok(())
}

fn check_files(dir: &Path) -> Result<(String, String)> {
    fn read<T: DeserializeOwned>(dir: &Path, name: &str) -> Result<T> {
        Ok(serde_json::from_slice(&fs::read(dir.join(name))?)?)
    }
    let project = read(dir, "project.json")?;
    let pages: Vec<Page> = read(dir, "pages.json")?;
    let review = read(dir, "review.json")?;
    let receipt = read(dir, "receipt.json")?;
    let xlsx = fs::read(dir.join("r1.xlsx"))?;
    let png = fs::read(dir.join("figure.png"))?;
    check(&project, pages.iter(), &review, &receipt, &xlsx, &png)?;
    Ok((sha256_hex(&png), sha256_hex(&xlsx)))
}

#[test]
#[ignore = "离线核对已导出的本次验收文件；需要 SOP_MODEL_ACCEPTANCE_PROOF"]
fn check_exported_proof() -> Result {
    let dir = path("SOP_MODEL_ACCEPTANCE_PROOF")?;
    let (png, xlsx) = check_files(&dir).map_err(|_| "导出证据缺失或未通过")?;
    println!("A01/O4 PNG {png}; 草稿 R1 XLSX {xlsx}");
    Ok(())
}

#[test]
#[ignore = "读取私有验收摘要和本次导出；需要 SOP_MODEL_ACCEPTANCE_PROOF"]
fn check_run_evidence() -> Result {
    let dir = path("SOP_MODEL_ACCEPTANCE_PROOF")?;
    let mut input = Vec::new();
    fs::File::open(dir.join("run-summary.json"))
        .and_then(|file| {
            file.take(model_diagnostics::SUMMARY_LIMIT + 1)
                .read_to_end(&mut input)
        })
        .map_err(|_| "验收摘要缺失或不可读")?;
    let report =
        model_diagnostics::evaluate(&input, || check_files(&dir).is_ok()).ok_or("验收摘要无效")?;
    println!("{}", serde_json::to_string(&report)?);
    if report.approved_artifacts_verified() {
        Ok(())
    } else {
        Err("没有通过本次真实模型验收，以 stage 为准".into())
    }
}
