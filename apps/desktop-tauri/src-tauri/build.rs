use std::env;
use std::error::Error;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    tauri_build::build();
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu") {
        return Ok(());
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    let profile_dir = out_dir
        .ancestors()
        .find(|dir| dir.file_name() == Some(OsStr::new("build")))
        .and_then(Path::parent)
        .ok_or("OUT_DIR 应位于 target/<三重组>/<配置>/build/ 之下")?;
    let staged =
        find_loader(profile_dir).ok_or("找不到 webview2-com-sys 放置的 WebView2Loader.dll")?;
    let embed = out_dir.join("WebView2Loader.dll");
    fs::copy(&staged, &embed)?;
    println!("cargo:rustc-env=WEBVIEW2_LOADER_DLL={}", embed.display());
    println!("cargo:rerun-if-changed={}", staged.display());
    Ok(())
}

fn find_loader(profile_dir: &Path) -> Option<PathBuf> {
    let direct = profile_dir.join("WebView2Loader.dll");
    if direct.is_file() {
        return Some(direct);
    }
    let mut pending = vec![profile_dir.join("build").join("webview2-com-sys")];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name() == Some(OsStr::new("WebView2Loader.dll"))
                && path.parent().and_then(Path::file_name) == Some(OsStr::new("x64"))
            {
                return Some(path);
            }
        }
    }
    None
}
