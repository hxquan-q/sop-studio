//! Encodes `target/wasm32-unknown-unknown/release/sop_authoring.wasm` into a
//! zero-WASI `craft:plugin@0.1.0` WebAssembly Component at `plugins/sop-authoring/sop-authoring.wasm`.
use std::path::PathBuf;
use wit_component::ComponentEncoder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .ok_or("missing workspace root")?;
    let core_wasm_path = workspace_root
        .join("target")
        .join("wasm32-unknown-unknown")
        .join("release")
        .join("sop_authoring.wasm");
    let raw_module = std::fs::read(&core_wasm_path)?;
    let component_bytes = ComponentEncoder::default()
        .module(&raw_module)?
        .validate(true)
        .encode()?;
    let out_path = manifest_dir.join("sop-authoring.wasm");
    std::fs::write(&out_path, &component_bytes)?;
    println!(
        "Encoded component: {} ({} bytes)",
        out_path.display(),
        component_bytes.len()
    );
    Ok(())
}
