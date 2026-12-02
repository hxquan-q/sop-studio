use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Serialize)]
pub struct Source {
    pub workbook: String,
    pub sheet: String,
}

#[derive(Clone, Serialize)]
pub struct Panel {
    pub index: usize,
    pub callouts: usize,
}

#[derive(Clone, Serialize)]
pub struct PageInfo {
    pub id: String,
    pub name: String,
    pub critical: bool,
    pub stage: String,
}

pub struct Page {
    pub info: PageInfo,
    pub steps: Vec<String>,
    pub params: Vec<String>,
    pub self_checks: Vec<String>,
    pub mutual_checks: Vec<String>,
    pub source: Source,
    pub panels: Vec<Panel>,
    pub images: Vec<std::path::PathBuf>,
}

pub struct Product {
    pub id: &'static str,
    pub name: String,
    pub pages: Vec<Page>,
}

#[derive(Serialize)]
pub struct ProductInfo<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub pages: Vec<&'a PageInfo>,
}

impl Product {
    pub fn info(&self) -> ProductInfo<'_> {
        ProductInfo {
            id: self.id,
            name: &self.name,
            pages: self.pages.iter().map(|page| &page.info).collect(),
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    product: String,
    processes: Vec<Process>,
}

#[derive(Deserialize)]
struct ProcessSource {
    source: String,
}

#[derive(Deserialize)]
struct Process {
    critical: bool,
    stage: String,
    pages: Vec<ManifestPage>,
}

#[derive(Deserialize)]
struct ManifestPage {
    page_code: String,
    sheet: String,
    name: String,
    critical: bool,
    steps: Vec<String>,
    params: Vec<String>,
    self_checks: Vec<String>,
    mutual_checks: Vec<String>,
}

#[derive(Deserialize)]
struct Layout {
    #[serde(default)]
    panels: Vec<LayoutPanel>,
}

#[derive(Deserialize)]
struct LayoutPanel {
    image: std::path::PathBuf,
    #[serde(default)]
    wedge_callouts: Vec<serde_json::Value>,
    #[serde(default)]
    lines: Vec<serde_json::Value>,
}

type LoadError = Box<dyn std::error::Error + Send + Sync>;

fn input<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let read_error = |error: &dyn std::error::Error| format!("{}: {error}", path.display());
    let bytes = fs::read(path).map_err(|error| read_error(&error))?;
    serde_json::from_slice(&bytes).map_err(|error| read_error(&error).into())
}

pub fn load(root: &Path) -> Result<Vec<Product>, LoadError> {
    let mut books = Vec::new();
    for id in ["1149", "1251"] {
        let data = root.join("stp");
        let manifest: Manifest = input(&data.join(format!("sop_manifest_{id}.json")))?;
        let layouts: BTreeMap<String, Layout> = input(
            &data
                .join("sop_renders")
                .join(id)
                .join(format!("v107_chroma_layouts_{id}.json")),
        )?;
        let origin: ProcessSource = input(&data.join(format!("process_{id}.json")))?;
        let workbook = origin
            .source
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| name.ends_with(".xlsx"))
            .ok_or_else(|| format!("{id}: 工艺记录未标明受控原件工作簿"))?;
        let mut pages = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for process in manifest.processes {
            for page in process.pages {
                if page.page_code.is_empty()
                    || !page
                        .page_code
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                    || !seen.insert(page.page_code.clone())
                {
                    return Err(format!("{id}: 无效或重复的工序页编号 {}", page.page_code).into());
                }
                let layout = layouts
                    .get(&page.page_code)
                    .ok_or_else(|| format!("{id}: 缺少工序页 {} 的布局", page.page_code))?;
                let panels = layout
                    .panels
                    .iter()
                    .enumerate()
                    .map(|(index, panel)| Panel {
                        index,
                        callouts: panel.wedge_callouts.len() + panel.lines.len(),
                    })
                    .collect();
                let images = layout
                    .panels
                    .iter()
                    .map(|panel| root.join(&panel.image))
                    .collect();
                pages.push(Page {
                    info: PageInfo {
                        id: page.page_code,
                        name: page.name,
                        critical: process.critical || page.critical,
                        stage: process.stage.clone(),
                    },
                    steps: page.steps,
                    params: page.params,
                    self_checks: page.self_checks,
                    mutual_checks: page.mutual_checks,
                    source: Source {
                        workbook: workbook.to_owned(),
                        sheet: page.sheet,
                    },
                    panels,
                    images,
                });
            }
        }
        books.push(Product {
            id,
            name: manifest.product,
            pages,
        });
    }
    Ok(books)
}
