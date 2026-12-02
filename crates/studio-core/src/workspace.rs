use crate::basis::Basis;
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf, time::Duration};
use tokio::{fs, process::Command, time};

#[derive(Deserialize, Serialize)]
pub struct Revision {
    pub reflowed_panels: Vec<usize>,
}

pub struct Location {
    pub number: u32,
    pub data: Revision,
}

pub struct Workspace {
    pub root: PathBuf,
    pub python: PathBuf,
    pub harness: PathBuf,
    pub basis: Basis,
}

impl Workspace {
    fn page_dir(&self, product: &str, page: &str) -> PathBuf {
        self.root.join(product).join(page)
    }

    pub fn revision_dir(&self, product: &str, page: &str, number: u32) -> PathBuf {
        self.page_dir(product, page).join(number.to_string())
    }

    pub async fn latest(&self, product: &str, page: &str) -> io::Result<Option<Location>> {
        let mut entries = match fs::read_dir(self.page_dir(product, page)).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut latest: Option<u32> = None;
        while let Some(entry) = entries.next_entry().await? {
            if entry.file_type().await?.is_dir()
                && let Some(number) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse::<u32>().ok())
            {
                latest = Some(latest.map_or(number, |current| current.max(number)));
            }
        }
        let Some(number) = latest else {
            return Ok(None);
        };
        let manifest = fs::read(
            self.revision_dir(product, page, number)
                .join("revision.json"),
        )
        .await?;
        let data = serde_json::from_slice(&manifest).map_err(io::Error::other)?;
        Ok(Some(Location { number, data }))
    }

    pub async fn compile(
        &self,
        product: &str,
        page: &str,
        number: u32,
        reflowed_panels: Vec<usize>,
    ) -> io::Result<Location> {
        self.basis.verify()?;
        let home = self.page_dir(product, page);
        fs::create_dir_all(&home).await?;
        let staging = tempfile::Builder::new()
            .prefix(".pending-")
            .tempdir_in(&home)?;
        let bundle = staging.path().join("artifacts");
        let mut process = Command::new(&self.python);
        process
            .arg(&self.harness)
            .args(["--product", product, "--page", page, "--out"])
            .arg(&bundle)
            .kill_on_drop(true);
        for panel in &reflowed_panels {
            process.arg("--reflow-panel").arg(panel.to_string());
        }
        let output = time::timeout(Duration::from_secs(90), process.output())
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "Harness 90 秒内未完成当前页")
            })??;
        self.basis.verify()?;
        if !output.status.success() {
            let report = String::from_utf8_lossy(&output.stderr);
            let message = report
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("无诊断输出");
            return Err(io::Error::other(format!("Harness 生成失败：{message}")));
        }
        for file in ["draft.xlsx", "preview.html"] {
            let metadata = fs::metadata(bundle.join(file)).await?;
            if !metadata.is_file() || metadata.len() == 0 {
                return Err(io::Error::other(format!("Harness 未写出 {file}")));
            }
        }
        let data = Revision { reflowed_panels };
        let record = serde_json::to_vec(&data).map_err(io::Error::other)?;
        fs::write(bundle.join("revision.json"), record).await?;
        // Only completed drafts become visible. A killed or rejected build never replaces the current one.
        fs::rename(&bundle, self.revision_dir(product, page, number)).await?;
        Ok(Location { number, data })
    }
}
