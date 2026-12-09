//! 对公开同名零件样件的 SOP 草稿执行只读校验。

use sop_model::{
    Page, Project, ReceiptWorkbook, ReviewState, RevisionReceipt, SelectorRole, ShapeKind,
    SignGate, ViewSource,
};
use sop_store::sha256_hex;
use sop_writer::{
    BookView, SourceBook,
    drawing::Drawing,
    package::{parse_rels, rels_path, resolve_target},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) const STEP_SHA: &str =
    "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870";
const HOLD_STEP: &str = "等待工程师确认装配位置";

pub(super) fn check<'a>(
    project: &Project,
    pages: impl IntoIterator<Item = &'a Page>,
    review: &ReviewState,
    receipt: &RevisionReceipt,
    xlsx: &[u8],
    png: &[u8],
) -> Result {
    let pages: Vec<_> = pages.into_iter().collect();
    assert_eq!(pages.len(), 2);
    let input = |code| {
        pages
            .iter()
            .copied()
            .find(|page| page.header.operation_code == code)
            .ok_or("缺少工序")
    };
    let (target, other) = (input("A01")?, input("A02")?);
    let [panel] = target.panels.as_slice() else {
        return Err("A01 必须恰有一张图".into());
    };
    assert!(other.panels.is_empty());
    let view = project
        .views
        .iter()
        .find(|view| view.id == panel.view_id)
        .ok_or("缺少 A01 图稿")?;
    let ViewSource::Cad { recipe } = &view.source else {
        return Err("A01 图稿不是 CAD 原件生成".into());
    };
    let focus: Vec<_> = recipe
        .selectors
        .iter()
        .filter(|selector| selector.role == SelectorRole::Focus)
        .map(|selector| selector.occurrence_path.as_str())
        .collect();
    assert_eq!(focus, ["2/5"]);
    let [revision] = review.history.revisions.as_slice() else {
        return Err("必须仅有一份修订".into());
    };
    assert_eq!(revision.number, 1);
    assert!(review.history.signatures.is_empty());
    assert!(
        review
            .gates
            .iter()
            .any(|gate| gate.revision == 1 && gate.gate == SignGate::Draft)
    );
    assert_eq!(receipt.project_id, project.id);
    assert_eq!(receipt.revision, 1);
    let book_sha = sha256_hex(xlsx);
    assert_eq!(receipt.xlsx_sha256, book_sha);
    assert_eq!(revision.file.sha256, book_sha);
    let book = BookView::open(xlsx)?;
    let sheet = book.sheet(&target.sheet_name)?;
    assert!(
        sheet.text("S1")?.as_deref() == Some("A01"),
        "A01 工序号不匹配"
    );
    assert!(
        sheet.text("B28")?.as_deref() == Some("PART-1"),
        "B28 不是已知 BOM 料号"
    );
    let [step] = target.steps.as_slice() else {
        return Err("A01 应有且仅有一句实际作业步骤".into());
    };
    assert!(
        !step.trim().is_empty() && step != HOLD_STEP,
        "必须用真正的步骤代替占位"
    );
    assert!(
        sheet.text("A5")? == Some(format!("1、{step}")),
        "A5 与已保存作业步骤不一致"
    );
    let from = sheet
        .shape(&panel.id)
        .and_then(|shape| shape.from)
        .ok_or("缺少 A01 锚点")?;
    assert_eq!((from.col, from.row), (14, 3));
    assert_eq!(
        sheet
            .shapes()
            .iter()
            .filter(|s| s.kind == ShapeKind::Picture)
            .count(),
        1
    );
    let other = book.sheet(&other.sheet_name)?;
    assert!(
        other.text("S1")?.as_deref() == Some("A02"),
        "A02 工序号不匹配"
    );
    assert!(
        other
            .shapes()
            .iter()
            .all(|shape| shape.kind != ShapeKind::Picture)
    );
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(
        embedded_png(xlsx, &target.sheet_name, &panel.id)? == png,
        "O4 内嵌图与下载 PNG 字节不一致"
    );
    let ReceiptWorkbook::Observed {
        embedded_pictures, ..
    } = &receipt.workbook
    else {
        return Err("归档回执没有观察图稿".into());
    };
    let [picture] = embedded_pictures.as_slice() else {
        return Err("归档必须仅有一张图".into());
    };
    assert_eq!(picture.sheet_name, target.sheet_name);
    assert_eq!(picture.drawing_name, panel.id);
    assert_eq!(picture.from_cell.as_deref(), Some("O4"));
    assert_eq!(picture.sha256, sha256_hex(png));
    Ok(())
}

/// 独立沿 OOXML 关系读字节，不能只信 API 回执或任意包内图片。
fn embedded_png(workbook: &[u8], sheet: &str, panel: &str) -> Result<Vec<u8>> {
    let book = SourceBook::open(workbook)?;
    let package = book.package();
    let sheet_part = &book
        .sheets()
        .iter()
        .find(|s| s.name == sheet)
        .ok_or("没有目标工作表")?
        .part;
    let drawing = parse_rels(&package.text(&rels_path(sheet_part))?)?
        .into_iter()
        .find(|rel| rel.kind() == "drawing" && !rel.external)
        .ok_or("没有工作表绘图关系")?;
    let drawing_part = resolve_target(sheet_part, &drawing.target);
    let anchor = Drawing::parse(&package.text(&drawing_part)?)?
        .anchors()?
        .into_iter()
        .find(|anchor| anchor.name == panel)
        .ok_or("没有指定工序图位锚点")?;
    let image = parse_rels(&package.text(&rels_path(&drawing_part))?)?
        .into_iter()
        .find(|rel| rel.kind() == "image" && !rel.external && anchor.embeds.contains(&rel.id))
        .ok_or("图位没有内嵌图片关系")?;
    Ok(package
        .get(&resolve_target(&drawing_part, &image.target))
        .ok_or("没有实际图片字节")?
        .to_vec())
}
