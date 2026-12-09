//! 核对即将写入工作簿的原生 CAD 图片。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use sop_model::{Page, Project, ViewSource};
use sop_writer::{DirMedia, MediaSource, WriteError};

use crate::store::sha256_hex;

struct CadPicture<'a> {
    page_id: &'a str,
    panel_id: &'a str,
    sha_prefix: &'a str,
}

pub(crate) struct ExportMedia<'a> {
    files: DirMedia,
    native: BTreeMap<&'a str, CadPicture<'a>>,
}

impl<'a> ExportMedia<'a> {
    pub(crate) fn new(root: PathBuf, project: &Project, pages: &'a [Page]) -> Self {
        let cad: BTreeSet<&str> = project
            .views
            .iter()
            .filter(|view| matches!(&view.source, ViewSource::Cad { .. }))
            .map(|view| view.id.as_str())
            .collect();
        let mut native = BTreeMap::new();
        for page in pages {
            for panel in &page.panels {
                if cad.contains(panel.view_id.as_str())
                    && let Some(sha_prefix) = render_digest(&panel.image)
                {
                    native.entry(panel.image.as_str()).or_insert(CadPicture {
                        page_id: &page.id,
                        panel_id: &panel.id,
                        sha_prefix,
                    });
                }
            }
        }
        Self {
            files: DirMedia(root),
            native,
        }
    }
}

impl MediaSource for ExportMedia<'_> {
    fn load(&self, path: &str) -> sop_writer::Result<Vec<u8>> {
        let bytes = self.files.load(path)?;
        if let Some(cad) = self.native.get(path)
            && !sha256_hex(&bytes).starts_with(cad.sha_prefix)
        {
            return Err(WriteError::InvalidPage(format!(
                "工序页 {} 的图位 {}：CAD 图片与记录的摘要不符，请恢复对应原图后重新生成",
                cad.page_id, cad.panel_id
            )));
        }
        Ok(bytes)
    }
}

// 原生出图按内容地址写入；历史图片和不带此地址的旧资料没有可比对的摘要。
fn render_digest(path: &str) -> Option<&str> {
    let prefix = path.strip_prefix("media/")?.strip_suffix(".png")?;
    (prefix.len() == 16
        && prefix
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then_some(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_only_registered_cad_picture_bytes_at_export() -> Result<(), Box<dyn std::error::Error>>
    {
        let here = tempfile::tempdir()?;
        let folder = here.path().join("media");
        std::fs::create_dir(&folder)?;
        let expected = b"\x89PNG\r\n\x1a\nexpected";
        let sha = sha256_hex(expected);
        let addressed = format!("media/{}.png", &sha[..16]);
        let old = "media/earlier.png";
        let native = [(
            addressed.as_str(),
            CadPicture {
                page_id: "A01",
                panel_id: "Panel_A01_0",
                sha_prefix: &sha[..16],
            },
        )]
        .into_iter()
        .collect();
        let media = ExportMedia {
            files: DirMedia(here.path().into()),
            native,
        };
        std::fs::write(here.path().join(&addressed), expected)?;
        assert_eq!(media.load(&addressed)?, expected);
        assert_eq!(render_digest(&addressed), Some(&sha[..16]));
        assert_eq!(render_digest(old), None);
        let old_bytes = b"\x89PNG\r\n\x1a\nanother";
        std::fs::write(here.path().join(&addressed), old_bytes)?;
        std::fs::write(here.path().join(old), old_bytes)?;
        assert!(
            matches!(media.load(&addressed), Err(WriteError::InvalidPage(reason)) if reason.contains("Panel_A01_0"))
        );
        assert_eq!(media.load(old)?, old_bytes);
        assert_eq!(std::fs::read(here.path().join(&addressed))?, old_bytes);
        Ok(())
    }
}
