use crate::catalog::Product;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Deserialize, PartialEq, Serialize)]
struct Stamp {
    path: PathBuf,
    length: u64,
    modified: SystemTime,
}

impl Stamp {
    fn read(path: PathBuf) -> io::Result<Self> {
        let info = fs::metadata(&path).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", path.display()))
        })?;
        if !info.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("不是文件：{}", path.display()),
            ));
        }
        Ok(Self {
            path,
            length: info.len(),
            modified: info.modified()?,
        })
    }

    fn matches(&self) -> bool {
        fs::metadata(&self.path).is_ok_and(|info| {
            info.is_file()
                && info.len() == self.length
                && info.modified().is_ok_and(|time| time == self.modified)
        })
    }
}

#[derive(Deserialize, PartialEq, Serialize)]
pub struct Basis(Vec<Stamp>);

fn changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "Harness 输入已更新。请用新的草稿工作区打开更新后的基线。",
    )
}

impl Basis {
    pub fn controlled(root: &Path) -> io::Result<Self> {
        let mut paths = Vec::new();
        for id in ["1149", "1251"] {
            paths.extend([
                root.join(format!("stp/sop_manifest_{id}.json")),
                root.join(format!("stp/process_{id}.json")),
                root.join(format!(
                    "stp/sop_renders/{id}/v107_chroma_layouts_{id}.json"
                )),
                root.join(format!("stp/ZX-{id}_eval.json")),
                root.join(format!("bom/ZX-{id}KM生产物料清单_V1.01.xls")),
            ]);
        }
        paths.extend([
            root.join("sop_harness/bom_qty_exceptions.json"),
            root.join("sop_harness/tolerance_exceptions.json"),
            root.join("sop_harness/fixed_assets/logo_cover.jpeg"),
            root.join("sop_harness/fixed_assets/logo_footer.jpeg"),
            root.join("sop_harness/fixed_assets/std_solder_joint.png"),
        ]);
        Ok(Self(
            paths
                .into_iter()
                .map(Stamp::read)
                .collect::<io::Result<_>>()?,
        ))
    }

    pub fn bind(mut self, root: &Path, books: &[Product], storage: &Path) -> io::Result<Self> {
        let mut images_and_originals = std::collections::BTreeSet::new();
        for page in books.iter().flat_map(|book| &book.pages) {
            images_and_originals.insert(root.join("sop").join(&page.source.workbook));
            images_and_originals.extend(page.images.iter().cloned());
        }
        self.0.extend(
            images_and_originals
                .into_iter()
                .map(Stamp::read)
                .collect::<io::Result<Vec<_>>>()?,
        );
        self.verify()?;
        let record = storage.join("basis.json");
        match fs::read(&record) {
            Ok(bytes) => {
                let previous: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                if previous != self {
                    return Err(changed());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut temp = tempfile::NamedTempFile::new_in(storage)?;
                serde_json::to_writer(temp.as_file_mut(), &self).map_err(io::Error::other)?;
                temp.persist_noclobber(record)?;
            }
            Err(error) => return Err(error),
        }
        Ok(self)
    }

    pub fn verify(&self) -> io::Result<()> {
        if self.0.iter().all(Stamp::matches) {
            Ok(())
        } else {
            Err(changed())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_source_invalidates_open_workspace() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source");
        fs::write(&source, b"original")?;
        let basis = Basis(vec![Stamp::read(source.clone())?]);
        basis.verify()?;
        fs::write(source, b"changed source")?;
        assert_eq!(
            basis.verify().err().map(|error| error.kind()),
            Some(io::ErrorKind::AlreadyExists)
        );
        Ok(())
    }
}
