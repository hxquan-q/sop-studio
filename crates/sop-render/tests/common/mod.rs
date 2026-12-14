use std::{
    error::Error,
    path::{Path, PathBuf},
};

use serde_json::Value;
use sop_render::Renderer;

pub fn open_cylinders(cli: &Path, work: &Path) -> Result<Renderer, Box<dyn Error>> {
    let step = PathBuf::from(std::env::var_os("SOP_PUBLIC_STEP").ok_or("缺少 SOP_PUBLIC_STEP")?);
    assert_eq!(
        sop_ingest::file_sha256(&step)?,
        "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
    );
    open_pinned(cli, &step, work)
}

pub fn open_pinned(cli: &Path, step: &Path, work: &Path) -> Result<Renderer, Box<dyn Error>> {
    let manifest: Value = serde_json::from_str(include_str!("../../../../scripts/sidecars.json"))?;
    let pin = manifest["x86_64-pc-windows-msvc"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == "solidcraft-cli"))
        .and_then(|item| item["version"].as_str())
        .ok_or("缺少当前 SolidCraft 固定版本")?;
    let native = Renderer::open(cli, step, work)?;
    assert_eq!(native.version(), pin);
    Ok(native)
}
