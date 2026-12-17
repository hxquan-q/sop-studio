//! 文件夹项目的存储流程：打开文件夹、按内容认出原件、资料齐没齐、导入进空项目、原件变了标出、
//! 改项目信息同步页眉、指认用处、生成的修订写进文件夹，以及 v5 库迁移。
//!
//! 运行：`cargo test -p sop-store --test folder`

use std::error::Error;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use serde_json::json;
use sop_ingest::{ProductDraft, ProjectMeta, import_project};
use sop_model::{
    Actor, FileRole, FolderImport, OperationKind, Panel, ProjectPatch, Quantity, Rect, Severity,
    SignGate, Source, SourceKind, SourceState, Verdict,
};
use sop_store::{
    FolderCache, FolderScan, ImportPlan, RecipeMaterial, RecipeUpdate, ScanOutcome, SourceFile,
    Store, StoreError, investigation_plan, require_listed, scan_folder,
};
use tempfile::TempDir;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

type TestResult = Result<(), Box<dyn Error>>;

const BUILTIN: &str = "a3-landscape";
const ENGINEER: Actor = Actor::Engineer { name: None };

/// 两道工序的工艺路线 CSV。
const ROUTE: &str = "工序路线表\n工序号,工序名称,关键工序\nA01,装配支架,是\nA02,检验,否\n";

fn text(cell: &str, value: &str) -> String {
    format!(r#"<c r="{cell}" t="inlineStr"><is><t>{value}</t></is></c>"#)
}

fn row(n: u32, cells: &[String]) -> String {
    format!(r#"<row r="{n}">{}</row>"#, cells.concat())
}

fn route_sheet() -> String {
    [
        row(1, &[text("A1", "工序号"), text("B1", "工序名称")]),
        row(2, &[text("A2", "A01"), text("B2", "装配支架")]),
    ]
    .concat()
}

fn bom_sheet() -> String {
    let header = [
        "SAP新物料编码",
        "序号",
        "物料描述（名称＋规格）",
        "数量",
        "单位",
    ];
    let line = ["PART-1", "1", "支架", "2", "PC"];
    let cells = |n: u32, values: &[&str]| -> Vec<String> {
        values
            .iter()
            .zip(["B", "C", "D", "E", "F"])
            .map(|(v, col)| text(&format!("{col}{n}"), v))
            .collect()
    };
    [row(1, &cells(1, &header)), row(2, &cells(2, &line))].concat()
}

/// 调试物料单：表头上方一行「料号：…」，接一行物料。
fn debug_sheet() -> String {
    [
        row(1, &[text("A1", "料号：DEBUG-KIT")]),
        row(
            2,
            &[
                text("A2", "序号"),
                text("B2", "SAP新物料编码"),
                text("C2", "物料描述（名称＋规格）"),
                text("D2", "数量"),
                text("E2", "单位"),
                text("F2", "备注"),
            ],
        ),
        row(
            3,
            &[
                text("A3", "1"),
                text("B3", "TUNE-1"),
                text("C3", "调谐螺杆\\M4x8"),
                text("D3", "3"),
                text("E3", "PC"),
                text("F3", "借用"),
            ],
        ),
    ]
    .concat()
}

/// xlsx 工作簿：每张表的表名和 sheetData 内容。
fn workbook(sheets: &[(&str, String)]) -> Result<Vec<u8>, Box<dyn Error>> {
    const SHEET_TYPE: &str =
        "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
    let numbered = 1..=sheets.len();
    let overrides: String = numbered
        .clone()
        .map(|n| {
            format!(
                r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="{SHEET_TYPE}"/>"#
            )
        })
        .collect();
    let manifest = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{overrides}</Types>"#
    );
    let root = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_owned();
    let entries: String = sheets
        .iter()
        .zip(numbered.clone())
        .map(|((name, _), n)| format!(r#"<sheet name="{name}" sheetId="{n}" r:id="rId{n}"/>"#))
        .collect();
    let book = format!(
        r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{entries}</sheets></workbook>"#
    );
    let rels: String = numbered
        .map(|n| format!(r#"<Relationship Id="rId{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{n}.xml"/>"#))
        .collect();
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
    );
    let mut parts = vec![
        ("[Content_Types].xml".to_owned(), manifest),
        ("_rels/.rels".to_owned(), root),
        ("xl/workbook.xml".to_owned(), book),
        ("xl/_rels/workbook.xml.rels".to_owned(), rels),
    ];
    for (i, (_, data)) in sheets.iter().enumerate() {
        parts.push((
            format!("xl/worksheets/sheet{}.xml", i + 1),
            format!(
                r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#
            ),
        ));
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in parts {
        zip.start_file(name, SimpleFileOptions::default())?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

/// SolidCraft 实例清单：根装配下一个对上 BOM 料号的实例。
fn assembly() -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(serde_json::to_vec(&json!([{"components": [
        {"id": 0, "parent": null, "name": "Root", "bodies": [], "children": [
            {"id": 2, "component": 90, "name": "PART-1:1"}
        ]},
        {"id": 90, "parent": 0, "name": "PART-1", "bodies": ["solid"], "children": []}
    ]}, {"rows": []}]))?)
}

fn path_str(path: &Path) -> Result<&str, Box<dyn Error>> {
    path.to_str()
        .ok_or_else(|| "临时路径不是合法 Unicode".into())
}

/// `dir` 下放好路线、BOM（在子文件夹里）和实例清单的项目文件夹 `新产品`。
fn stocked(dir: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let folder = dir.join("新产品");
    fs::create_dir_all(folder.join("资料"))?;
    fs::write(folder.join("路线.csv"), ROUTE)?;
    fs::write(
        folder.join("资料").join("清单.xlsx"),
        workbook(&[
            ("封面", row(1, &[text("A1", "生产物料清单")])),
            ("生产物料清单", bom_sheet()),
            ("调试物料单", debug_sheet()),
        ])?,
    )?;
    fs::write(folder.join("实例.json"), assembly()?)?;
    Ok(folder)
}

fn scan(store: &Store, cache: &FolderCache, id: &str) -> Result<FolderScan, Box<dyn Error>> {
    Ok(scan_folder(&store.folder_snapshot(id)?, cache)?)
}

fn ready(scan: FolderScan) -> Result<ImportPlan, Box<dyn Error>> {
    match scan.outcome {
        ScanOutcome::Ready(plan) => Ok(plan),
        ScanOutcome::Settled(import) => Err(format!("资料应已齐全：{import:?}").into()),
    }
}

fn waiting(scan: &FolderScan) -> Option<(&[FileRole], &[FileRole], &[String])> {
    match &scan.outcome {
        ScanOutcome::Settled(FolderImport::Waiting {
            missing,
            duplicated,
            ambiguous,
        }) => Some((missing, duplicated, ambiguous)),
        _ => None,
    }
}

fn roles<'a>(scan: &'a FolderScan, path: &str) -> Option<&'a [FileRole]> {
    scan.files
        .iter()
        .find(|f| f.path == path)
        .map(|f| f.recognized.as_slice())
}

/// 照服务端自动导入的做法读出导入结果。
fn draft(store: &Store, id: &str, plan: &ImportPlan) -> Result<ProductDraft, Box<dyn Error>> {
    let project = store.project(id)?;
    let meta = ProjectMeta {
        id: project.id,
        name: project.name,
        model: project.model,
        revision: project.revision,
    };
    Ok(import_project(
        meta,
        &plan.route.path,
        &plan.bom.path,
        &fs::read(&plan.geometry.path)?,
        &[],
    )?)
}

fn import(store: &mut Store, id: &str, plan: &ImportPlan) -> TestResult {
    let draft = draft(store, id, plan)?;
    let sources = [&plan.route, &plan.bom, &plan.geometry].map(|f| SourceFile {
        name: &f.rel,
        path: &f.path,
    });
    store.import_into(id, draft, &sources, None, None)?;
    Ok(())
}

#[test]
fn opening_a_folder_twice_gives_the_same_project() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = dir.path().join("新产品");
    let path = path_str(&folder)?;

    let opened = store.open_folder(path)?;
    assert_eq!(
        (
            opened.id.as_str(),
            opened.name.as_str(),
            opened.model.as_str(),
            opened.revision.as_str()
        ),
        ("p1", "新产品", "", "")
    );
    assert_eq!(opened.folder.as_deref(), Some(path));
    assert!(folder.is_dir(), "文件夹不存在时新建");
    assert!(opened.route.is_empty() && opened.book.is_empty());
    assert!(store.pages("p1")?.is_empty());
    assert!(matches!(
        store.ingest_record("p1"),
        Err(StoreError::NotFound(_))
    ));

    assert_eq!(store.open_folder(&format!("{path}/"))?, opened);
    #[cfg(windows)]
    assert_eq!(
        store.open_folder(&path.to_uppercase())?,
        opened,
        "Windows 上路径不分大小写"
    );
    assert_eq!(store.folder_project(path)?.as_deref(), Some("p1"));
    let other = dir.path().join("另一个");
    assert_eq!(store.open_folder(path_str(&other)?)?.id, "p2");
    assert!(matches!(
        store.open_folder("相对/路径"),
        Err(StoreError::Invalid(_))
    ));

    // 文件夹挪走后重新定位；不能定到别的项目的文件夹。
    let moved = dir.path().join("挪过去");
    fs::rename(&folder, &moved)?;
    let relocate = |to: &Path| -> Result<ProjectPatch, Box<dyn Error>> {
        Ok(ProjectPatch {
            folder: Some(path_str(to)?.to_owned()),
            ..ProjectPatch::default()
        })
    };
    assert!(matches!(
        store.update_project_meta("p1", None, &ENGINEER, relocate(&other)?),
        Err(StoreError::Conflict(_))
    ));
    let relocated = store.update_project_meta("p1", None, &ENGINEER, relocate(&moved)?)?;
    assert_eq!(relocated.folder.as_deref(), Some(path_str(&moved)?));
    assert_eq!(store.open_folder(path_str(&moved)?)?.id, "p1");
    Ok(())
}

#[test]
fn drive_roots_and_the_store_are_not_project_folders() -> TestResult {
    let dir = TempDir::new()?;
    let data = dir.path().join("data");
    let mut store = Store::open(&data)?;
    let drive = dir.path().ancestors().last().ok_or("临时目录没有根")?;
    for refused in [
        drive.to_path_buf(),
        data.clone(),
        data.join("projects").join("新产品"),
    ] {
        assert!(
            matches!(
                store.open_folder(path_str(&refused)?),
                Err(StoreError::Invalid(_))
            ),
            "{}",
            refused.display()
        );
    }
    assert!(!data.join("projects").join("新产品").exists());
    assert!(store.projects()?.is_empty());

    let id = store.open_folder(path_str(&dir.path().join("新产品"))?)?.id;
    assert!(matches!(
        store.update_project_meta(
            &id,
            None,
            &ENGINEER,
            ProjectPatch {
                folder: Some(path_str(&data)?.to_owned()),
                ..ProjectPatch::default()
            }
        ),
        Err(StoreError::Invalid(_))
    ));
    Ok(())
}

#[test]
fn only_the_selected_finished_sop_changes_the_import_stamp() -> TestResult {
    let dir = TempDir::new()?;
    let folder = stocked(dir.path())?;
    let mut store = Store::open(dir.path().join("data"))?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    let cache = FolderCache::default();
    let none = ready(scan(&store, &cache, &id)?)?;
    let reference = "参考.xlsx";
    fs::write(folder.join(reference), "所选参考")?;
    store.assign_file_role(&id, &ENGINEER, reference, Some(FileRole::FinishedSop))?;
    let selected = ready(scan(&store, &cache, &id)?)?;
    assert_eq!(
        selected.sop.as_ref().map(|f| f.rel.as_str()),
        Some(reference)
    );
    assert!(selected.stamp != none.stamp);
    fs::write(folder.join(reference), "重新保存参考工作簿")?;
    let changed = ready(scan(&store, &cache, &id)?)?;
    assert!(changed.sop.is_none(), "新版内容不能继承人工指认");
    assert!(changed.stamp == none.stamp);
    store.assign_file_role(&id, &ENGINEER, reference, Some(FileRole::FinishedSop))?;
    let rebound = ready(scan(&store, &cache, &id)?)?;
    assert_eq!(
        rebound.sop.as_ref().map(|file| file.rel.as_str()),
        Some(reference)
    );
    assert!(rebound.stamp != selected.stamp);
    let another = "另一份参考.xlsx";
    fs::write(folder.join(another), "另一个参考")?;
    assert!(ready(scan(&store, &cache, &id)?)?.stamp == rebound.stamp);
    store.assign_file_role(&id, &ENGINEER, another, Some(FileRole::FinishedSop))?;
    let ambiguous = ready(scan(&store, &cache, &id)?)?;
    assert!(ambiguous.sop.is_none());
    assert!(ambiguous.stamp == none.stamp);
    Ok(())
}

#[test]
fn investigation_only_stamps_bom_and_step_and_does_not_enable_import() -> TestResult {
    let dir = TempDir::new()?;
    let folder = stocked(dir.path())?;
    fs::remove_file(folder.join("路线.csv"))?;
    fs::remove_file(folder.join("实例.json"))?;
    fs::write(folder.join("整机.dat"), "ISO-10303-21;\nHEADER;\nENDSEC;\n")?;
    let mut store = Store::open(dir.path().join("data"))?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    let cache = FolderCache::default();
    let snapshot = store.folder_snapshot(&id)?;
    let plan = investigation_plan(&snapshot, &cache)?;
    assert_eq!(plan.bom.rel, "资料/清单.xlsx");
    assert_eq!(plan.step.rel, "整机.dat");
    for file in [&plan.bom, &plan.step] {
        assert_eq!(file.path, folder.join(&file.rel));
        let source = fs::File::open(&file.path)?;
        assert!(plan.stamp.matches_file(&file.rel, &source)?);
    }
    let reference = "参考.xlsx";
    fs::write(folder.join(reference), "所选参考")?;
    store.assign_file_role(&id, &ENGINEER, reference, Some(FileRole::FinishedSop))?;
    let mut snapshot = store.folder_snapshot(&id)?;
    assert!(investigation_plan(&snapshot, &cache)?.stamp == plan.stamp);
    assert_eq!(
        waiting(&scan_folder(&snapshot, &cache)?),
        Some((&[FileRole::Route][..], &[][..], &[][..]))
    );
    snapshot.imported = true;
    assert!(investigation_plan(&snapshot, &cache).is_err());
    snapshot.imported = false;
    fs::write(folder.join("路线.csv"), ROUTE)?;
    assert!(investigation_plan(&snapshot, &cache).is_err());
    let ordinary = ready(scan_folder(&snapshot, &cache)?)?;
    assert!(ordinary.step);
    assert_eq!(ordinary.sop.ok_or("正式导入缺少成品 SOP")?.rel, reference);
    Ok(())
}

#[test]
fn investigation_requires_unique_originals_and_a_complete_listing() -> TestResult {
    let dir = TempDir::new()?;
    let folder = stocked(dir.path())?;
    fs::remove_file(folder.join("路线.csv"))?;
    let mut store = Store::open(dir.path().join("data"))?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    let cache = FolderCache::default();
    let snapshot = store.folder_snapshot(&id)?;
    let plan = || investigation_plan(&snapshot, &cache);
    assert!(plan().is_err(), "只有实例清单");
    store.assign_file_role(&id, &ENGINEER, "实例.json", Some(FileRole::Step))?;
    assert!(investigation_plan(&store.folder_snapshot(&id)?, &cache).is_err());
    fs::write(folder.join("整机.step"), "ISO-10303-21;")?;
    assert!(plan().is_err(), "STEP 与实例清单并存");
    fs::remove_file(folder.join("实例.json"))?;
    plan()?;
    for name in ["资料/清单.xlsx", "整机.step"] {
        let source = folder.join(name);
        let duplicate = folder.join("副本");
        fs::copy(&source, &duplicate)?;
        assert!(plan().is_err(), "重复 {name}");
        fs::remove_file(&duplicate)?;
        let hidden = folder.join(".临时移走");
        fs::rename(&source, &hidden)?;
        assert!(plan().is_err(), "缺少 {name}");
        fs::rename(&hidden, &source)?;
    }
    plan()?;
    fs::create_dir_all(folder.join("一/二/三/四"))?;
    assert!(plan().is_err(), "目录截断");
    Ok(())
}

#[test]
fn investigation_only_resolves_ambiguous_files_with_a_current_assignment() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = dir.path().join("资料夹");
    let id = store.open_folder(path_str(&folder)?)?.id;
    let cache = FolderCache::default();
    let name = "两用.xlsx";
    let mut sheets = vec![("路线", route_sheet()), ("生产物料清单", bom_sheet())];
    fs::write(folder.join(name), workbook(&sheets)?)?;
    fs::write(folder.join("整机.step"), "ISO-10303-21;")?;
    assert!(investigation_plan(&store.folder_snapshot(&id)?, &cache).is_err());
    store.assign_file_role(&id, &ENGINEER, name, Some(FileRole::Bom))?;
    let snapshot = store.folder_snapshot(&id)?;
    let plan = investigation_plan(&snapshot, &cache)?;
    assert_eq!(plan.bom.rel, name);
    let mut revision = snapshot.clone();
    let digest = snapshot.role_fingerprints[name].clone();
    revision.revisions.push(digest);
    assert!(investigation_plan(&revision, &cache).is_err());
    let extra = folder.join("未指认.xlsx");
    fs::copy(&plan.bom.path, &extra)?;
    assert!(investigation_plan(&snapshot, &cache).is_err());
    fs::remove_file(extra)?;
    sheets.push(("调试物料单", debug_sheet()));
    fs::write(&plan.bom.path, workbook(&sheets)?)?;
    let updated = fs::File::open(&plan.bom.path)?;
    assert!(!plan.stamp.matches_file(name, &updated)?);
    assert!(investigation_plan(&snapshot, &cache).is_err());
    Ok(())
}

#[test]
fn files_are_recognized_by_content() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = dir.path().join("资料夹");
    let id = store.open_folder(path_str(&folder)?)?.id;
    // 文件名和扩展名都不说明用处。
    fs::write(folder.join("甲"), ROUTE)?;
    fs::write(
        folder.join("乙.dat"),
        workbook(&[("生产物料清单", bom_sheet())])?,
    )?;
    fs::write(
        folder.join("丙.txt"),
        "\u{feff}ISO-10303-21;\nHEADER;\nENDSEC;\n",
    )?;
    fs::write(folder.join("丁"), assembly()?)?;
    fs::write(folder.join("说明.txt"), "随资料附的说明")?;
    fs::write(folder.join(".隐藏.csv"), ROUTE)?;
    fs::write(folder.join("~$乙.xlsx"), "锁")?;
    let cache = FolderCache::default();

    let scanned = scan(&store, &cache, &id)?;
    let listed: Vec<(&str, &[FileRole])> = scanned
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.recognized.as_slice()))
        .collect();
    assert_eq!(
        listed,
        [
            ("丁", &[FileRole::Assembly][..]),
            ("丙.txt", &[FileRole::Step][..]),
            ("乙.dat", &[FileRole::Bom][..]),
            ("甲", &[FileRole::Route][..]),
            ("说明.txt", &[][..]),
        ]
    );
    assert_eq!(
        waiting(&scanned),
        Some((&[][..], &[FileRole::Step, FileRole::Assembly][..], &[][..])),
        "STEP 和实例清单合起来只能有一份"
    );

    fs::remove_file(folder.join("丙.txt"))?;
    let plan = ready(scan(&store, &cache, &id)?)?;
    assert_eq!(
        [
            plan.route.rel.as_str(),
            plan.bom.rel.as_str(),
            plan.geometry.rel.as_str()
        ],
        ["甲", "乙.dat", "丁"]
    );
    assert!(!plan.step && plan.sop.is_none());

    // 一份工作簿里既有路线表又有生产物料清单：两种用处都认出，没指认前算认不准。
    fs::write(
        folder.join("两用.xlsx"),
        workbook(&[("路线", route_sheet()), ("生产物料清单", bom_sheet())])?,
    )?;
    let scanned = scan(&store, &cache, &id)?;
    assert_eq!(
        roles(&scanned, "两用.xlsx"),
        Some(&[FileRole::Route, FileRole::Bom][..])
    );
    assert_eq!(
        waiting(&scanned),
        Some((&[][..], &[][..], &["两用.xlsx".to_owned()][..]))
    );

    // 指认优先于识别；指认成路线后路线有两份。
    store.assign_file_role(&id, &ENGINEER, "两用.xlsx", Some(FileRole::Route))?;
    let scanned = scan(&store, &cache, &id)?;
    assert_eq!(
        scanned
            .files
            .iter()
            .find(|f| f.path == "两用.xlsx")
            .and_then(|f| f.assigned),
        Some(FileRole::Route)
    );
    assert_eq!(
        waiting(&scanned),
        Some((&[][..], &[FileRole::Route][..], &[][..]))
    );
    fs::remove_file(folder.join("甲"))?;
    assert_eq!(ready(scan(&store, &cache, &id)?)?.route.rel, "两用.xlsx");

    // 撤销指认后又认不准，路线跟着缺。
    store.assign_file_role(&id, &ENGINEER, "两用.xlsx", None)?;
    let scanned = scan(&store, &cache, &id)?;
    assert!(scanned.files.iter().all(|f| f.assigned.is_none()));
    assert_eq!(
        waiting(&scanned),
        Some((
            &[FileRole::Route][..],
            &[][..],
            &["两用.xlsx".to_owned()][..]
        ))
    );
    assert!(matches!(
        store.assign_file_role(&id, &ENGINEER, "没有.csv", Some(FileRole::Route)),
        Err(StoreError::NotFound(_))
    ));
    assert!(matches!(
        store.assign_file_role(&id, &ENGINEER, "../外面.csv", Some(FileRole::Route)),
        Err(StoreError::Invalid(_))
    ));
    // 只认扫描列出的写法。
    fs::create_dir(folder.join("子"))?;
    fs::write(folder.join("子").join("附注.txt"), "随资料附的说明")?;
    require_listed(&folder, "子/附注.txt")?;
    for unlisted in [
        "子/./附注.txt",
        "子//附注.txt",
        "子/附注.TXT",
        "子/附注.txt/",
    ] {
        assert!(
            matches!(
                require_listed(&folder, unlisted),
                Err(StoreError::NotFound(_))
            ),
            "{unlisted}"
        );
    }
    fs::remove_dir_all(folder.join("子"))?;

    // 再放一份 BOM：多份的列出来。
    fs::write(
        folder.join("BOM 备份.xlsx"),
        workbook(&[("生产物料清单", bom_sheet())])?,
    )?;
    fs::remove_file(folder.join("两用.xlsx"))?;
    assert_eq!(
        waiting(&scan(&store, &cache, &id)?),
        Some((&[FileRole::Route][..], &[FileRole::Bom][..], &[][..]))
    );
    Ok(())
}

#[test]
fn a_long_route_is_recognized_from_its_head() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = dir.path().join("长路线");
    let id = store.open_folder(path_str(&folder)?)?.id;
    let mut route = String::from("工序号,工序名称\n");
    for n in 0..40_000 {
        route.push_str(&format!("B{n:05},装配第{n}步\n"));
    }
    assert!(route.len() > 512 * 1024);
    fs::write(folder.join("路线.csv"), route)?;

    let scanned = scan(&store, &FolderCache::default(), &id)?;
    assert_eq!(roles(&scanned, "路线.csv"), Some(&[FileRole::Route][..]));
    Ok(())
}

#[test]
fn listing_stops_at_four_levels() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = dir.path().join("深");
    let id = store.open_folder(path_str(&folder)?)?.id;
    let third = folder.join("一").join("二").join("三");
    fs::create_dir_all(third.join("四"))?;
    fs::write(third.join("第四层.txt"), "在")?;
    fs::write(third.join("四").join("第五层.txt"), "不列")?;

    let scanned = scan(&store, &FolderCache::default(), &id)?;
    let listed: Vec<&str> = scanned.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(listed, ["一/二/三/第四层.txt"]);
    assert!(scanned.truncated);
    assert_eq!(
        waiting(&scanned),
        Some((
            &[FileRole::Route, FileRole::Bom, FileRole::Step][..],
            &[][..],
            &[][..]
        ))
    );
    Ok(())
}

#[test]
fn a_truncated_listing_does_not_import() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = stocked(dir.path())?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    // 第 5 层还有一份 BOM：列出的部分各恰好一份，整个文件夹里却有两份。
    let deep = folder.join("一").join("二").join("三").join("四");
    fs::create_dir_all(&deep)?;
    fs::write(
        deep.join("清单副本.xlsx"),
        workbook(&[("生产物料清单", bom_sheet())])?,
    )?;
    let cache = FolderCache::default();

    let scanned = scan(&store, &cache, &id)?;
    assert!(scanned.truncated);
    assert_eq!(waiting(&scanned), Some((&[][..], &[][..], &[][..])));

    fs::remove_dir_all(folder.join("一"))?;
    let scanned = scan(&store, &cache, &id)?;
    assert!(!scanned.truncated);
    ready(scanned)?;
    Ok(())
}

#[test]
fn investigation_keeps_its_originals_until_the_same_sources_gain_a_route() -> TestResult {
    use sop_model::ImportWorkbookEvidence;
    use sop_store::{WorkbookImportEvidence, sha256_hex};

    let dir = TempDir::new()?;
    let root = dir.path().join("data");
    let mut store = Store::open(&root)?;
    let folder = stocked(dir.path())?;
    let project = store.open_folder(path_str(&folder)?)?;
    let id = &project.id;
    let cache = FolderCache::default();
    let plan = ready(scan(&store, &cache, id)?)?;
    let full = draft(&store, id, &plan)?;
    let mut investigation = full.clone();
    investigation.project.route.clear();
    fs::remove_file(&plan.route.path)?;
    fs::remove_file(&plan.geometry.path)?;
    let step_path = folder.join("装配.step");
    let step_bytes = b"ISO-10303-21;\nEND-ISO-10303-21;";
    fs::write(&step_path, step_bytes)?;
    let bom = SourceFile {
        name: &plan.bom.rel,
        path: &plan.bom.path,
    };
    let step = SourceFile {
        name: "装配.step",
        path: &step_path,
    };
    let evidence = ImportWorkbookEvidence {
        path: bom.name.into(),
        sha256: sha256_hex(&fs::read(bom.path)?),
        declarations: Default::default(),
    };
    let save = |store: &mut Store| {
        store.save_investigation(id, investigation.clone(), &[bom, step], evidence.clone())
    };
    assert!(!store.investigation_ready(id)?);
    assert_eq!(save(&mut store)?, project);
    drop(store);
    let mut store = Store::open(&root)?;
    assert!(store.investigation_ready(id)?);
    assert!(matches!(save(&mut store), Err(StoreError::Conflict(_))));
    assert!(matches!(store.library(), Err(StoreError::NotFound(_))));
    let snapshot = store.folder_snapshot(id)?;
    assert!(!snapshot.imported);
    assert_eq!(snapshot.project, project);
    assert!(store.pages(id)?.is_empty() && store.revisions(id)?.is_empty());
    let record = store.ingest_record(id)?;
    assert_eq!(record.bom, full.bom);
    assert_eq!(record.matches, full.matches);
    store.check_problems(id, None)?;
    fs::write(step.path, b"changed")?;
    let changed = scan(&store, &cache, id)?;
    assert!(matches!(
        changed.outcome,
        ScanOutcome::Settled(FolderImport::Failed { .. })
    ));
    assert!(
        changed
            .files
            .iter()
            .any(|f| f.path == step.name && f.source == Some(SourceState::Changed))
    );
    fs::write(step.path, step_bytes)?;
    assert_eq!(snapshot.sources.len(), 2);
    let (archived_step, stored) = store.step_source(id)?;
    assert_eq!(stored, record.sources[1]);
    let archived_bom = store.project_file(id, "sources/资料/清单.xlsx")?;

    fs::write(&plan.route.path, ROUTE)?;
    ready(scan(&store, &cache, id)?)?;
    let route = SourceFile {
        name: &plan.route.rel,
        path: &plan.route.path,
    };
    let import = |store: &mut Store, sources: &[SourceFile<'_>], index| {
        store.import_into_with_workbook_evidence(
            id,
            full.clone(),
            sources,
            index,
            None,
            WorkbookImportEvidence {
                bom_source: Some(evidence.clone()),
                reference_assessment: None,
            },
        )
    };
    let sources = [route, bom, step];
    let renamed = SourceFile {
        name: "另一份.step",
        ..step
    };
    assert!(import(&mut store, &[route, bom, renamed], Some(2)).is_err());
    assert!(import(&mut store, &sources, None).is_err());
    assert!(import(&mut store, &sources, Some(0)).is_err());
    for file in [step, bom] {
        let original = fs::read(file.path)?;
        fs::write(file.path, b"changed")?;
        assert!(matches!(
            import(&mut store, &sources, Some(2)),
            Err(StoreError::Conflict(_))
        ));
        fs::write(file.path, original)?;
    }
    let missing = SourceFile {
        name: "缺失.xlsx",
        path: &plan.geometry.path,
    };
    assert!(import(&mut store, &[route, bom, step, missing], Some(2)).is_err());
    assert!(!store.project_file(id, "sources/路线.csv")?.exists());
    assert_eq!(store.ingest_record(id)?, record);
    assert_eq!(fs::read(&archived_bom)?, fs::read(bom.path)?);
    assert_eq!(fs::read(&archived_step)?, step_bytes);
    assert!(store.investigation_ready(id)?);

    import(&mut store, &sources, Some(2))?;
    drop(store);
    let mut store = Store::open(&root)?;
    assert!(!store.investigation_ready(id)?);
    assert!(store.folder_snapshot(id)?.imported);
    assert_eq!(store.pages(id)?.len(), 2);
    assert_eq!(store.ingest_record(id)?.sources[1..], record.sources);
    // 重现归档记录已落盘、数据库事务尚未提交就重启的状态。
    store.put_project(&project, &[])?;
    drop(store);
    let mut store = Store::open(&root)?;
    assert!(store.investigation_ready(id)?);
    assert_eq!(store.ingest_record(id)?, record);
    import(&mut store, &sources, Some(2))?;
    assert_eq!(store.pages(id)?.len(), 2);
    assert_eq!(store.step_source(id)?, (archived_step, stored));
    assert!(matches!(save(&mut store), Err(StoreError::Conflict(_))));
    Ok(())
}

#[test]
fn interrupted_folder_import_reuses_only_identical_files_until_pages_commit() -> TestResult {
    let dir = TempDir::new()?;
    let root = dir.path().join("data");
    let folder = stocked(dir.path())?;
    let mut store = Store::open(&root)?;
    let empty = store.open_folder(path_str(&folder)?)?;
    let id = &empty.id;
    let cache = FolderCache::default();
    let plan = ready(scan(&store, &cache, id)?)?;
    let original = draft(&store, id, &plan)?;
    let sources = [&plan.route, &plan.bom, &plan.geometry].map(|file| SourceFile {
        name: &file.rel,
        path: &file.path,
    });
    let import = |s: &mut Store| s.import_into(id, original.clone(), &sources, None, None);
    // 调查第一次归档只写完 BOM，重启后直接提供路线进行正式导入。
    let saved = store.project_file(id, &format!("sources/{}", plan.bom.rel))?;
    fs::create_dir_all(saved.parent().ok_or("原件目录")?)?;
    fs::write(&saved, b"other")?;
    assert!(import(&mut store).is_err());
    assert_eq!(fs::read(&saved)?, b"other");
    fs::copy(&plan.bom.path, &saved)?;
    import(&mut store)?;
    // 保留全部归档文件、恢复事务前的空项目状态，模拟正式导入中断。
    store.put_project(&empty, &[])?;
    drop(store);
    let mut store = Store::open(&root)?;
    assert!(!store.folder_snapshot(id)?.imported);
    assert!(matches!(
        store.ingest_record(id),
        Err(StoreError::NotFound(_))
    ));
    ready(scan(&store, &cache, id)?)?;
    import(&mut store)?;
    assert_eq!(store.pages(id)?.len(), 2);
    assert!(store.folder_snapshot(id)?.imported);
    Ok(())
}

#[test]
fn imports_into_the_empty_project_and_marks_changed_sources() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = stocked(dir.path())?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    let cache = FolderCache::default();

    let plan = ready(scan(&store, &cache, &id)?)?;
    assert_eq!(
        [
            plan.route.rel.as_str(),
            plan.bom.rel.as_str(),
            plan.geometry.rel.as_str()
        ],
        ["路线.csv", "资料/清单.xlsx", "实例.json"]
    );
    import(&mut store, &id, &plan)?;

    let project = store.project(&id)?;
    assert_eq!(
        (project.id.as_str(), project.name.as_str()),
        (id.as_str(), "新产品")
    );
    assert_eq!(project.folder.as_deref(), Some(path_str(&folder)?));
    assert_eq!(project.route.len(), 2);
    let pages = store.pages(&id)?;
    assert_eq!(
        pages.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        ["A01", "A02"]
    );
    assert!(pages.iter().all(|p| p.layout_id == BUILTIN));
    assert_eq!(pages[0].header.product, "新产品");
    let record = store.ingest_record(&id)?;
    assert_eq!(
        record
            .sources
            .iter()
            .map(|s| s.path.as_str())
            .collect::<Vec<_>>(),
        [
            "sources/路线.csv",
            "sources/资料/清单.xlsx",
            "sources/实例.json"
        ]
    );
    assert_eq!(record.bom.len(), 1);
    let [debug] = record.bom_sheets.as_slice() else {
        return Err(format!("应只读出调试物料单：{:?}", record.bom_sheets).into());
    };
    let line = record
        .bom_line(Some("调试物料单"), 3)
        .ok_or("导入记录里缺调试物料单第3行")?;
    assert_eq!(
        (
            debug.name.as_str(),
            debug.fields[0].value.as_str(),
            line.part_no.as_str(),
            line.specification.as_deref(),
            line.remark.as_deref(),
            line.source.reference.as_str(),
        ),
        (
            "调试物料单",
            "DEBUG-KIT",
            "TUNE-1",
            Some("M4x8"),
            Some("借用"),
            "调试物料单第3行"
        )
    );
    assert_eq!(
        fs::read(store.project_file(&id, "sources/资料/清单.xlsx")?)?,
        fs::read(folder.join("资料").join("清单.xlsx"))?,
        "原件复制进存储"
    );

    // 已导入过的项目不能再导入。
    let again = draft(&store, &id, &plan)?;
    assert!(matches!(
        store.import_into(&id, again, &[], None, None),
        Err(StoreError::Conflict(_))
    ));
    assert!(matches!(
        store.check_import(&id, &["路线.csv"]),
        Err(StoreError::Conflict(_))
    ));

    let scanned = scan(&store, &cache, &id)?;
    assert!(matches!(
        &scanned.outcome,
        ScanOutcome::Settled(FolderImport::Imported { changed }) if changed.is_empty()
    ));
    assert_eq!(
        scanned
            .files
            .iter()
            .filter(|f| f.source == Some(SourceState::Current))
            .count(),
        3
    );

    // 改了路线、删了实例清单：只标出，不重新导入。
    fs::write(folder.join("路线.csv"), format!("{ROUTE}A03,包装,否\n"))?;
    fs::remove_file(folder.join("实例.json"))?;
    let scanned = scan(&store, &cache, &id)?;
    let ScanOutcome::Settled(FolderImport::Imported { changed }) = &scanned.outcome else {
        return Err("应是已导入".into());
    };
    assert_eq!(changed, &["路线.csv", "实例.json"]);
    assert_eq!(
        scanned
            .files
            .iter()
            .find(|f| f.path == "路线.csv")
            .and_then(|f| f.source),
        Some(SourceState::Changed)
    );
    assert_eq!(store.project(&id)?.route.len(), 2);
    Ok(())
}

/// 刚打开的文件夹还没导入、也没有公司库，check 照常返回。
#[test]
fn check_runs_before_the_first_import() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = stocked(dir.path())?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    assert!(store.check_problems(&id, None)?.problems.is_empty());
    Ok(())
}

#[test]
fn project_info_reaches_page_headers_and_revisions_land_in_the_folder() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = stocked(dir.path())?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    let cache = FolderCache::default();
    let plan = ready(scan(&store, &cache, &id)?)?;
    import(&mut store, &id, &plan)?;
    let before = store.versioned_page(&id, "A01")?.version;
    let model = store.project(&id)?.model;
    // 有工序页以后，Agent 改名称或型号会改到页眉，不是草稿，只由工程师改。
    let agent = Actor::SubAgent {
        agent_id: "sub-1".into(),
    };
    let refused = store.update_project_meta(
        &id,
        None,
        &agent,
        ProjectPatch {
            model: Some("N-9".into()),
            ..ProjectPatch::default()
        },
    );
    assert!(
        matches!(refused, Err(StoreError::Conflict(_))),
        "{refused:?}"
    );
    assert_eq!(store.project(&id)?.model, model);
    assert_eq!(store.versioned_page(&id, "A01")?.version, before);

    let first = store.generate(&id)?;
    assert_eq!(first.output_skipped, None);
    let output = folder.join("输出");
    let (stored, bytes) = store.revision_bytes(&id, first.number)?;
    assert_eq!(stored, first);
    assert_eq!(fs::read(output.join("新产品_R1.xlsx"))?, bytes);
    let scanned = scan(&store, &cache, &id)?;
    assert!(
        roles(&scanned, "输出/新产品_R1.xlsx").is_some_and(|r| r.contains(&FileRole::Revision))
    );

    let updated = store.update_project_meta(
        &id,
        None,
        &ENGINEER,
        ProjectPatch {
            name: Some("新产品/样机".into()),
            model: Some("N-2".into()),
            revision: Some("V1".into()),
            folder: None,
        },
    )?;
    assert_eq!(
        (
            updated.name.as_str(),
            updated.model.as_str(),
            updated.revision.as_str()
        ),
        ("新产品/样机", "N-2", "V1")
    );
    for page_id in ["A01", "A02"] {
        let page = store.versioned_page(&id, page_id)?;
        assert_eq!(page.page.header.product, "新产品/样机 N-2");
        assert_eq!(page.version, before + 1);
    }
    // 拼出的页眉不变也不行：名称和型号各自是工程师给的值。
    let same_header = store.update_project_meta(
        &id,
        None,
        &agent,
        ProjectPatch {
            name: Some("新产品/样机 N-2".into()),
            model: Some(String::new()),
            ..ProjectPatch::default()
        },
    );
    assert!(
        matches!(same_header, Err(StoreError::Conflict(_))),
        "{same_header:?}"
    );
    assert_eq!(store.project(&id)?.model, "N-2");
    store.update_project_meta(
        &id,
        None,
        &ENGINEER,
        ProjectPatch {
            revision: Some("V2".into()),
            ..ProjectPatch::default()
        },
    )?;
    assert_eq!(
        store.versioned_page(&id, "A01")?.version,
        before + 1,
        "只改版本不动页面"
    );
    assert!(matches!(
        store.update_project_meta(
            &id,
            None,
            &ENGINEER,
            ProjectPatch {
                name: Some(" ".into()),
                ..ProjectPatch::default()
            }
        ),
        Err(StoreError::Invalid(_))
    ));

    // 工程师正在 Excel 里改的同名文件不覆盖。
    let edited = output.join("新产品_样机_R2.xlsx");
    fs::write(&edited, "工程师的改动")?;
    let second = store.generate(&id)?;
    assert_eq!(second.number, 2);
    assert!(
        second
            .output_skipped
            .as_deref()
            .is_some_and(|r| r.contains("已有同名文件")),
        "{second:?}"
    );
    assert_eq!(fs::read_to_string(&edited)?, "工程师的改动");
    assert_eq!(fs::read_dir(&output)?.count(), 2, "没留下临时文件");
    assert_eq!(
        store.revision_bytes(&id, 2)?.0.output_skipped,
        None,
        "原因不随修订保存"
    );
    Ok(())
}

#[test]
fn output_is_not_written_into_a_moved_folder() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = stocked(dir.path())?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    let plan = ready(scan(&store, &FolderCache::default(), &id)?)?;
    import(&mut store, &id, &plan)?;

    fs::rename(&folder, dir.path().join("挪走了"))?;
    let rev = store.generate(&id)?;
    assert_eq!(rev.number, 1);
    assert!(
        rev.output_skipped
            .as_deref()
            .is_some_and(|r| r.contains("不在原位置")),
        "{rev:?}"
    );
    assert!(!folder.exists(), "旧位置不重建");
    Ok(())
}

#[test]
fn a_failed_output_copy_does_not_fail_generation() -> TestResult {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = stocked(dir.path())?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    let plan = ready(scan(&store, &FolderCache::default(), &id)?)?;
    import(&mut store, &id, &plan)?;

    // 「输出」被一份普通文件占着，写不进去。
    fs::write(folder.join("输出"), "不是文件夹")?;
    let rev = store.generate(&id)?;
    assert!(
        rev.output_skipped
            .as_deref()
            .is_some_and(|r| r.contains("失败")),
        "{rev:?}"
    );
    assert_eq!(store.revisions(&id)?.len(), 1);
    Ok(())
}

#[test]
fn a_version_5_store_migrates_to_version_7() -> TestResult {
    let dir = TempDir::new()?;
    let root = dir.path().join("data");
    let project: sop_model::Project = serde_json::from_value(json!({
        "id": "old", "name": "旧项目", "model": "M-1", "revision": "V1.00",
        "route": [], "book": [], "views": [], "datums": [], "substitutions": []
    }))?;
    Store::open(&root)?.put_project(&project, &[])?;
    // 退回 v5 的结构：没有文件夹列、索引和指认表。
    let db = rusqlite::Connection::open(root.join("studio.sqlite"))?;
    db.execute_batch(
        "DROP INDEX projects_folder;
         ALTER TABLE projects DROP COLUMN folder;
         DROP TABLE folder_roles;
         UPDATE meta SET value = '5' WHERE key = 'schema';",
    )?;
    drop(db);

    let mut store = Store::open(&root)?;
    assert_eq!(store.project("old")?, project);
    let folder = dir.path().join("新产品");
    let opened = store.open_folder(path_str(&folder)?)?;
    assert_eq!(store.open_folder(path_str(&folder)?)?.id, opened.id);
    fs::write(folder.join("路线.csv"), ROUTE)?;
    store.assign_file_role(&opened.id, &ENGINEER, "路线.csv", Some(FileRole::Route))?;
    drop(store);
    let db = rusqlite::Connection::open(root.join("studio.sqlite"))?;
    let version: String = db.query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| {
        r.get(0)
    })?;
    assert_eq!(version, "7");
    Ok(())
}

#[test]
fn legacy_roles_remain_in_their_original_binding_until_reconfirmed() -> TestResult {
    let dir = TempDir::new()?;
    let root = dir.path().join("data");
    let original = dir.path().join("原资料目录");
    let replacement = dir.path().join("另一个资料目录");
    let mut store = Store::open(&root)?;
    let id = store.open_folder(path_str(&original)?)?.id;
    let file = "资料.txt";
    fs::write(original.join(file), "旧原件")?;
    fs::create_dir_all(&replacement)?;
    fs::write(replacement.join(file), "同名的新原件")?;
    store.assign_file_role(&id, &ENGINEER, file, Some(FileRole::Route))?;
    drop(store);
    let db = rusqlite::Connection::open(root.join("studio.sqlite"))?;
    db.execute_batch(
        "ALTER TABLE folder_roles DROP COLUMN file_sha256;
         ALTER TABLE folder_roles DROP COLUMN bound_folder;
         UPDATE meta SET value = '6' WHERE key = 'schema';",
    )?;
    drop(db);

    let mut store = Store::open(&root)?;
    let cache = FolderCache::default();
    let before = scan(&store, &cache, &id)?;
    assert_eq!(before.files[0].assigned, Some(FileRole::Route));
    store.update_project_meta(
        &id,
        None,
        &ENGINEER,
        ProjectPatch {
            folder: Some(path_str(&replacement)?.into()),
            ..ProjectPatch::default()
        },
    )?;
    assert!(scan(&store, &cache, &id)?.files[0].assigned.is_none());
    store.assign_file_role(&id, &ENGINEER, file, Some(FileRole::Bom))?;
    assert_eq!(
        scan(&store, &cache, &id)?.files[0].assigned,
        Some(FileRole::Bom)
    );
    Ok(())
}

// 走真实的文件夹输入和工序配方，不预填子物料表的 parent_row 或 BOM 审计输入。
fn audit_secondary_bom_allocation(allocated: &str, child_required: bool) -> TestResult {
    const SHEET: &str = "子装配清单";
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    let folder = dir.path().join("合成装配");
    fs::create_dir(&folder)?;
    fs::write(
        folder.join("路线.csv"),
        "工序路线表\n工序号,工序名称,关键工序\nA01,配件装配,否\n",
    )?;

    let cells = |n: u32, values: [&str; 5]| {
        row(
            n,
            &values
                .into_iter()
                .zip(["A", "B", "C", "D", "E"])
                .map(|(value, col)| text(&format!("{col}{n}"), value))
                .collect::<Vec<_>>(),
        )
    };
    let header = [
        "序号",
        "SAP新物料编码",
        "物料描述（名称＋规格）",
        "数量",
        "单位",
    ];
    let main = [
        cells(1, header),
        cells(2, ["1", "PART-A", "组件", "1", "PC"]),
        cells(3, ["2", "PART-B", "无关配件", "1", "PC"]),
    ]
    .concat();
    let secondary = [
        row(1, &[text("A1", "版本: PART-B")]),
        row(2, &[text("A2", "料号: PART-A")]),
        cells(3, header),
        cells(4, ["1", "SCREW-C", "螺钉", "2", "PC"]),
    ]
    .concat();
    fs::write(
        folder.join("清单.xlsx"),
        workbook(&[("生产物料清单", main), (SHEET, secondary)])?,
    )?;
    fs::write(
        folder.join("实例.json"),
        serde_json::to_vec(&json!({"components":[
            {"id":0,"parent":null,"name":"Root","bodies":[],"children":[
                {"id":2,"component":90,"name":"PART-A:1"},
                {"id":3,"component":91,"name":"PART-B:1"}
            ]},
            {"id":90,"parent":0,"name":"PART-A","bodies":["solid"],"children":[]},
            {"id":91,"parent":0,"name":"PART-B","bodies":["solid"],"children":[]}
        ]}))?,
    )?;

    let project = store.open_folder(path_str(&folder)?)?;
    let id = &project.id;
    let plan = ready(scan(&store, &FolderCache::default(), id)?)?;
    import(&mut store, id, &plan)?;
    let record = store.ingest_record(id)?;
    let selected = record
        .bom
        .iter()
        .find(|line| line.part_no == allocated)
        .ok_or("缺少主料")?;
    let [secondary] = record.bom_sheets.as_slice() else {
        return Err("应只有一张子装配表".into());
    };
    let [child] = secondary.lines.as_slice() else {
        return Err("子装配表应只有一行".into());
    };
    assert_eq!(child.part_no, "SCREW-C");
    assert_eq!(child.qty_product, Some(Quantity::Count { value: 2 }));
    let parent = record
        .bom
        .iter()
        .find(|line| Some(line.row) == secondary.parent_row)
        .map(|line| line.part_no.as_str());
    assert_eq!(
        secondary
            .fields
            .iter()
            .map(|field| (field.label.as_deref(), field.value.as_str()))
            .collect::<Vec<_>>(),
        [(Some("版本"), "PART-B"), (Some("料号"), "PART-A")]
    );

    let page = store.save_recipe(
        id,
        "A01",
        RecipeUpdate {
            by: "工程师".into(),
            base_version: None,
            basis: "合成工艺卡".into(),
            kind: OperationKind::Assembly,
            hsf: false,
            esd: false,
            no_new_material: false,
            steps: vec!["按工艺卡装入配件".into()],
            materials: vec![RecipeMaterial::Bom {
                bom_row: selected.row,
                sheet: None,
                name: None,
                quantity: Quantity::Count { value: 1 },
                basis: Source {
                    kind: SourceKind::Engineer,
                    reference: "合成工艺卡".into(),
                    note: None,
                },
            }],
            parameters: Vec::new(),
        },
    )?;
    assert_eq!(
        page.materials
            .iter()
            .map(|m| m.part_no.as_str())
            .collect::<Vec<_>>(),
        [allocated]
    );

    let revision = store.generate(id)?;
    let (_, bytes) = store.revision_bytes(id, revision.number)?;
    let book = sop_writer::BookView::open(&bytes)?;
    assert_eq!(book.sheet("A01")?.text("B28")?.as_deref(), Some(allocated));
    let review = store.review(id)?;
    let audit = review
        .audits
        .iter()
        .find(|audit| audit.revision == revision.number)
        .ok_or("缺少归档工序的复审")?;
    let child_id = format!("bom:{SHEET}:{}:allocation", child.row);
    let result = audit.findings.iter().find(|finding| finding.id == child_id);
    let child_amount = result.map(|finding| {
        (
            finding.severity,
            finding.expected.as_deref(),
            finding.actual.as_deref(),
        )
    });
    let gate = store.gate(id, revision.number)?.gate;
    assert_eq!(
        child_amount,
        child_required.then_some((Severity::Review, Some("2"), Some("0"))),
        "整件分料 {allocated}；子表父料 {parent:?}；复审 {:?}；门禁 {gate:?}；发现 {:#?}",
        audit.verdict,
        audit.findings
    );
    assert_eq!(parent, Some("PART-A"));
    if let Some(finding) = result {
        assert!(finding.sources.contains(&child.source));
    }
    // 两个控制都仅分一件主料，另外一件主料本身仍需人工核对。
    assert_eq!(audit.verdict, Verdict::NeedsReview);
    assert_eq!(gate, SignGate::NeedsConfirmation);
    Ok(())
}

#[test]
fn secondary_bom_keeps_child_shortage_when_only_unrelated_part_is_allocated() -> TestResult {
    audit_secondary_bom_allocation("PART-B", true)
}

#[test]
fn secondary_bom_accepts_child_as_covered_when_its_parent_is_allocated_whole() -> TestResult {
    audit_secondary_bom_allocation("PART-A", false)
}

#[test]
fn output_dir_files_are_not_recognized_as_controlled_sources() -> TestResult {
    let dir = TempDir::new()?;
    let folder = stocked(dir.path())?;
    let mut store = Store::open(dir.path().join("data-1"))?;
    let id = store.open_folder(path_str(&folder)?)?.id;
    let cache = FolderCache::default();
    let plan = ready(scan(&store, &cache, &id)?)?;
    import(&mut store, &id, &plan)?;

    // 在 A01 上放一张图位并生成带图工作簿到「输出/」，确保其字节满足 finished_sop 的识别条件。
    let mut pages = store.pages(&id)?;
    let media = store.project_file(&id, "media")?;
    fs::create_dir_all(&media)?;
    fs::write(media.join("a01.png"), b"\x89PNG\r\n\x1a\n")?;
    let a01 = pages
        .iter_mut()
        .find(|page| page.id == "A01")
        .ok_or("缺少 A01")?;
    a01.panels.push(Panel {
        id: "Panel_A01_0".into(),
        view_id: "Panel_A01_0".into(),
        image: "media/a01.png".into(),
        rect: Rect {
            x: 0,
            y: 0,
            cx: 360_000,
            cy: 360_000,
        },
    });
    store.put_project(&store.project(&id)?, &pages)?;
    let rev = store.generate(&id)?;
    let (_, bytes) = store.revision_bytes(&id, rev.number)?;
    let output_name = format!("输出/{}_R{}.xlsx", store.project(&id)?.name, rev.number);
    assert!(folder.join(&output_name).is_file());
    assert_eq!(
        roles(&scan(&store, &cache, &id)?, &output_name),
        Some([FileRole::Revision].as_slice())
    );

    // 在根目录放一份同样满足成品 SOP 特征的参考件，并在「输出/」里再放一份 BOM 和路线副本。
    fs::write(folder.join("参考SOP.xlsx"), &bytes)?;
    fs::write(
        folder.join("输出/导出清单.xlsx"),
        workbook(&[("BOM", bom_sheet())])?,
    )?;
    fs::write(folder.join("输出/导出路线.csv"), ROUTE)?;

    // 换用全新的存储重新打开该文件夹：没有历史修订记录时，「输出/」下的文件也不能被误认成原件或参考版式。
    let mut fresh = Store::open(dir.path().join("data-2"))?;
    let reopened = fresh.open_folder(path_str(&folder)?)?.id;
    let scanned = scan(&fresh, &FolderCache::default(), &reopened)?;
    assert_eq!(
        roles(&scanned, "参考SOP.xlsx"),
        Some([FileRole::FinishedSop].as_slice())
    );
    assert_eq!(roles(&scanned, &output_name), Some([].as_slice()));
    assert_eq!(roles(&scanned, "输出/导出清单.xlsx"), Some([].as_slice()));
    assert_eq!(roles(&scanned, "输出/导出路线.csv"), Some([].as_slice()));
    let next = ready(scanned)?;
    assert_eq!(
        next.sop.as_ref().map(|file| file.rel.as_str()),
        Some("参考SOP.xlsx")
    );
    Ok(())
}
