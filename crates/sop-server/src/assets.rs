use std::fs;
use std::path::{Component, Path, PathBuf};

/// 一个界面文件。
pub struct Asset {
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// 界面文件的来源：命令行用构建目录，桌面应用用打包进程序的资源。
pub trait WebAssets: Send + Sync {
    /// `path` 不带开头的 `/`，例如 `index.html`、`assets/app.js`。
    fn get(&self, path: &str) -> Option<Asset>;
}

/// 从 `apps/web/dist` 这样的构建目录读界面文件。
pub struct DirAssets(pub PathBuf);

impl WebAssets for DirAssets {
    fn get(&self, path: &str) -> Option<Asset> {
        let rel = Path::new(path);
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        let bytes = fs::read(self.0.join(rel)).ok()?;
        Some(Asset {
            bytes,
            mime: mime_for(path).to_owned(),
        })
    }
}

/// 按扩展名给出内容类型，只覆盖界面和工作簿实际用到的几种。
pub(crate) fn mime_for(path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "emf" => "image/x-emf",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "xlsx" => XLSX,
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        _ => "application/octet-stream",
    }
}

pub(crate) const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
