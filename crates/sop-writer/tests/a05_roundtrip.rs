//! 用真实夹具核对写出器：从修订 1 的整书抽出版式模板，按页面数据重写每一页，
//! 再与原书同名表逐项比对受管单元格的文字、有值格的样式，以及工序图、标注、
//! 勾选框的位置和外观。
//!
//! 夹具含真实资料，不进仓库。运行：`cargo test -p sop-writer --test a05_roundtrip -- --ignored`。
//! 夹具目录取 `SOP_FIXTURE_DIR`，未设置时取 `apps/web/fixtures`。

use std::error::Error;
use std::path::{Path, PathBuf};
use std::{env, fs};

use sop_model::{CompanyLibrary, Page};
use sop_writer::template::managed_cells;
use sop_writer::{BookSheetInput, BookView, DirMedia, SourceBook, extract_template, write_book};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_dir() -> PathBuf {
    env::var_os("SOP_FIXTURE_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/fixtures"),
        PathBuf::from,
    )
}

fn pages(dir: &Path) -> Result<Vec<Page>, Box<dyn Error>> {
    let mut out = Vec::new();
    let mut paths: Vec<PathBuf> = fs::read_dir(dir.join("pages"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    for p in paths {
        if p.extension().is_some_and(|e| e == "json") {
            out.push(serde_json::from_str(&fs::read_to_string(&p)?)?);
        }
    }
    Ok(out)
}

#[test]
#[ignore = "需要本地真实夹具"]
fn rewritten_pages_match_original_book() -> TestResult {
    let dir = fixture_dir();
    let library: CompanyLibrary =
        serde_json::from_str(&fs::read_to_string(dir.join("library.json"))?)?;
    let original_bytes = fs::read(dir.join("revisions/1.xlsx"))?;
    let source = SourceBook::open(&original_bytes)?;
    let original = BookView::open(&original_bytes)?;
    let pages = pages(&dir)?;
    assert!(!pages.is_empty(), "夹具里没有页面");

    let mut problems = Vec::new();
    for page in &pages {
        let layout = library
            .layouts
            .iter()
            .find(|l| l.id == page.layout_id)
            .ok_or_else(|| format!("找不到版式 {}", page.layout_id))?;
        let template = extract_template(&source, &page.sheet_name, layout)?;
        let book = write_book(
            &template,
            layout,
            &[BookSheetInput {
                page,
                hidden: false,
            }],
            &DirMedia(dir.clone()),
        )?;
        let written = BookView::open(&book.to_bytes()?)?;
        assert_eq!(written.sheet_names(), vec![page.sheet_name.clone()]);
        let got = written.sheet(&page.sheet_name)?;
        let want = original.sheet(&page.sheet_name)?;

        for cell in managed_cells(&layout.map)? {
            let at = cell.to_string();
            let (g, w) = (got.text(&at)?, want.text(&at)?);
            if g != w {
                problems.push(format!("{} {at} 文字：写出 {g:?}，原书 {w:?}", page.id));
            }
            // 原书空格用的是不带字体和对齐的样式；模板改用同位置有值时的样式，
            // 边框和底色相同，空着时看起来一样。所以只核对有值格的样式。
            if w.is_some() {
                let (g, w) = (got.style(&at)?, want.style(&at)?);
                if g != w {
                    problems.push(format!("{} {at} 样式：写出 {g:?}，原书 {w:?}", page.id));
                }
            }
        }

        let mut names: Vec<String> = page.panels.iter().map(|p| p.id.clone()).collect();
        names.extend(page.callouts.iter().map(|c| c.id.clone()));
        names.extend(layout.map.checkboxes.iter().map(|c| c.shape.clone()));
        for name in names {
            match (got.shape(&name), want.shape(&name)) {
                (Some(g), Some(w)) => {
                    let checks = [
                        ("from", g.from != w.from),
                        ("to", g.to != w.to),
                        ("off", g.off != w.off),
                        ("ext", g.ext != w.ext),
                        ("adj", g.adj != w.adj),
                        ("fill", g.fill != w.fill),
                        ("text", g.text != w.text),
                    ];
                    for (what, differs) in checks {
                        if differs {
                            problems.push(format!(
                                "{} 形状 {name} 的 {what} 不同：\n  写出 {g:?}\n  原书 {w:?}",
                                page.id
                            ));
                        }
                    }
                }
                (g, w) => problems.push(format!(
                    "{} 形状 {name}：写出{}，原书{}",
                    page.id,
                    if g.is_some() { "有" } else { "无" },
                    if w.is_some() { "有" } else { "无" }
                )),
            }
        }
        let extra: Vec<&str> = got
            .shapes()
            .iter()
            .filter(|s| want.shape(&s.name).is_none())
            .map(|s| s.name.as_str())
            .collect();
        if !extra.is_empty() {
            problems.push(format!("{} 写出多了形状 {extra:?}", page.id));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}
