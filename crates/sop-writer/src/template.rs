//! 受控版式模板：从整书抽出一张工序表做模板，读回模板文件，并把若干张表组装成工作簿。

use std::collections::{BTreeMap, BTreeSet};

use sop_model::{Layout, RecognizedSheet, ReferenceSheetClassification, SheetKind, SheetMap};

use crate::cellref::{self, CellRef};
use crate::drawing::Drawing;
use crate::error::{Result, WriteError};
use crate::package::{self, Package, Relationship};
use crate::sheet::SheetXml;
use crate::xml;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const CT_SHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const CT_DRAWING: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";

/// 工序图形状名前缀；抽模板和写页面时都会先清掉旧的工序图。
pub const PANEL_PREFIX: &str = "Panel_";
/// 标注形状名前缀。
pub const CALLOUT_PREFIX: &str = "Callout_";
/// 勾选框形状名前缀；模板里带这个前缀的形状都必须在版式中登记，否则会把来源页的勾选状态带到每一页。
pub const CHECKBOX_PREFIX: &str = "Chk_";

/// 模板与写出工作簿支持的图片格式。
const IMAGE_TYPES: [(&str, &str); 6] = [
    ("png", "image/png"),
    ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"),
    ("gif", "image/gif"),
    ("emf", "image/x-emf"),
    ("wmf", "image/x-wmf"),
];

/// 模板表里不支持的元素：批注、页眉页脚图片、表格、OLE、控件、背景图。
const UNSUPPORTED: [&str; 6] = [
    "legacyDrawing",
    "legacyDrawingHF",
    "tableParts",
    "oleObjects",
    "controls",
    "picture",
];

/// 工作簿里登记的一张表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetEntry {
    pub name: String,
    /// 包内部件名，如 `xl/worksheets/sheet3.xml`。
    pub part: String,
    pub hidden: bool,
}

/// 打开的源工作簿。
#[derive(Debug, Clone)]
pub struct SourceBook {
    pkg: Package,
    sheets: Vec<SheetEntry>,
    /// 工作表名到打印区域（如 `A1:AD47`）。
    print_areas: BTreeMap<String, String>,
    reference_roles: BTreeMap<String, ReferenceSheetClassification>,
    reviewed_roles: BTreeMap<String, Option<SheetKind>>,
    shared_raw: Vec<String>,
    shared_text: Vec<String>,
    styles: Vec<u8>,
    theme: Option<Vec<u8>>,
}

impl SourceBook {
    pub fn open(bytes: &[u8]) -> Result<Self> {
        Self::from_package(Package::from_bytes(bytes)?)
    }

    pub fn from_package(pkg: Package) -> Result<Self> {
        let root_rels = package::parse_rels(&pkg.text("_rels/.rels")?)?;
        let wb_part = root_rels
            .iter()
            .find(|r| r.kind() == "officeDocument")
            .map(|r| package::resolve_target("", &r.target))
            .ok_or_else(|| WriteError::Template("包里没有登记工作簿".into()))?;
        let wb = pkg.text(&wb_part)?;
        let wb_rels = package::parse_rels(&pkg.text(&package::rels_path(&wb_part))?)?;
        let by_kind = |kind: &str| {
            wb_rels
                .iter()
                .find(|r| r.kind() == kind)
                .map(|r| package::resolve_target(&wb_part, &r.target))
        };

        let mut sheets = Vec::new();
        for el in xml::elements(&wb, "sheet")? {
            let name = el
                .attr("name")
                .ok_or_else(|| WriteError::Template("工作表没有名字".into()))?;
            let id = el
                .attr("id")
                .ok_or_else(|| WriteError::Template(format!("工作表 {name} 没有关系 ID")))?;
            let part = wb_rels
                .iter()
                .find(|r| r.id == id)
                .map(|r| package::resolve_target(&wb_part, &r.target))
                .ok_or_else(|| WriteError::Template(format!("工作表 {name} 的关系 {id} 不存在")))?;
            let hidden = el.attr("state").is_some_and(|s| s != "visible");
            sheets.push(SheetEntry { name, part, hidden });
        }
        let print_areas = print_areas(&wb, &sheets)?;
        let reference_roles = reference_roles(&wb, &sheets)?;

        let (shared_raw, shared_text) = match by_kind("sharedStrings") {
            Some(p) => shared_strings(&pkg.text(&p)?)?,
            None => (Vec::new(), Vec::new()),
        };
        let styles_part =
            by_kind("styles").ok_or_else(|| WriteError::Template("工作簿没有样式表".into()))?;
        let styles = part_bytes(&pkg, &styles_part)?;
        let theme = by_kind("theme").map(|p| part_bytes(&pkg, &p)).transpose()?;
        Ok(Self {
            pkg,
            sheets,
            print_areas,
            reference_roles,
            reviewed_roles: BTreeMap::new(),
            shared_raw,
            shared_text,
            styles,
            theme,
        })
    }

    pub fn package(&self) -> &Package {
        &self.pkg
    }

    pub fn sheets(&self) -> &[SheetEntry] {
        &self.sheets
    }

    /// 工作簿给这张表登记的打印区域，只取第一段，如 `A1:AD47`。
    pub fn print_area(&self, sheet: &str) -> Option<&str> {
        self.print_areas.get(sheet).map(String::as_str)
    }

    pub fn reference_classification(&self, sheet: &str) -> ReferenceSheetClassification {
        self.reference_roles
            .get(sheet)
            .copied()
            .unwrap_or(ReferenceSheetClassification::NotDeclared)
    }

    /// 单独附上本机对同一已核验原件的用途决定，不改原文件或本书自身声明。
    pub fn with_reviewed_reference_roles(
        mut self,
        roles: BTreeMap<String, Option<SheetKind>>,
    ) -> Self {
        self.reviewed_roles = roles;
        self
    }

    /// 受控混合工作簿只允许由明确的可见工序表抽母版；完全没有角色的旧书保持原判读。
    pub fn allows_operation_template(&self, sheet: &str) -> bool {
        self.entry(sheet).is_ok_and(|entry| {
            if self.reference_roles.is_empty() && self.reviewed_roles.is_empty() {
                return true;
            }
            let human = self.reviewed_roles.get(sheet).copied().flatten();
            !entry.hidden
                && matches!(
                    (self.reference_classification(sheet), human),
                    (
                        ReferenceSheetClassification::Declared {
                            sheet_kind: SheetKind::Operation,
                        },
                        Some(SheetKind::Operation) | None
                    ) | (
                        ReferenceSheetClassification::NotDeclared,
                        Some(SheetKind::Operation)
                    )
                )
        })
    }

    /// 判断是否可自动选用。带声明时只接受工序；旧书仍须有图片与合并区的视觉信号。
    pub fn operation_template_candidate(&self, sheet: &RecognizedSheet) -> bool {
        self.entry(&sheet.name).is_ok_and(|entry| !entry.hidden)
            && self.allows_operation_template(&sheet.name)
            && if self.reference_roles.is_empty() && self.reviewed_roles.is_empty() {
                sheet.sop
            } else {
                !matches!(
                    sheet.classification,
                    Some(ReferenceSheetClassification::UnreadableSheet)
                )
            }
    }

    /// 样式表原文。
    pub(crate) fn styles_xml(&self) -> &[u8] {
        &self.styles
    }

    /// 工作表部件原文。
    pub(crate) fn sheet_text(&self, name: &str) -> Result<String> {
        self.pkg.text(&self.entry(name)?.part)
    }

    /// 共享字符串表（已解出的文字）。
    pub fn shared_strings(&self) -> &[String] {
        &self.shared_text
    }

    fn entry(&self, name: &str) -> Result<&SheetEntry> {
        self.sheets
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| WriteError::Template(format!("工作簿里没有工作表 {name}")))
    }

    fn rels_of(&self, part: &str) -> Result<Vec<Relationship>> {
        let path = package::rels_path(part);
        if self.pkg.get(&path).is_none() {
            return Ok(Vec::new());
        }
        package::parse_rels(&self.pkg.text(&path)?)
    }

    /// 工作表原文，不做任何改动。
    pub fn sheet_xml(&self, name: &str) -> Result<SheetXml> {
        SheetXml::parse(&self.pkg.text(&self.entry(name)?.part)?)
    }

    /// 工作表引用的绘图部件原文。
    pub fn drawing_xml(&self, name: &str) -> Result<Option<String>> {
        let entry = self.entry(name)?;
        match self
            .rels_of(&entry.part)?
            .into_iter()
            .find(|r| r.kind() == "drawing" && !r.external)
        {
            Some(rel) => Ok(Some(
                self.pkg
                    .text(&package::resolve_target(&entry.part, &rel.target))?,
            )),
            None => Ok(None),
        }
    }

    /// 把一张表取成可写的模板：共享字符串改成内联，去掉打印机设置和选中标记。
    /// 含批注、表格、控件等不支持的内容时报错。
    pub fn template(&self, name: &str) -> Result<Template> {
        let entry = self.entry(name)?;
        let mut text = self.pkg.text(&entry.part)?;
        for local in UNSUPPORTED {
            if !xml::elements(&text, local)?.is_empty() {
                return Err(WriteError::Template(format!(
                    "工作表 {name} 含不支持的 {local}"
                )));
            }
        }
        let mut drawing_rel = None;
        for rel in self.rels_of(&entry.part)? {
            match rel.kind() {
                "drawing" if drawing_rel.is_none() && !rel.external => drawing_rel = Some(rel),
                "printerSettings" => {}
                kind => {
                    return Err(WriteError::Template(format!(
                        "工作表 {name} 含不支持的关系 {kind}"
                    )));
                }
            }
        }
        strip_attrs(&mut text, "pageSetup", |k| {
            !xml::is_ns_decl(k) && k.contains(':') && xml::local(k) == "id"
        })?;
        strip_attrs(&mut text, "sheetView", |k| k == "tabSelected")?;
        let mut sheet = SheetXml::parse(&text)?;
        sheet.inline_shared(&self.shared_raw)?;
        let drawing = match drawing_rel {
            Some(rel) => Some(self.template_drawing(&entry.part, rel)?),
            None => None,
        };
        Ok(Template {
            sheet,
            drawing,
            styles: self.styles.clone(),
            theme: self.theme.clone(),
        })
    }

    fn template_drawing(&self, sheet_part: &str, rel: Relationship) -> Result<TemplateDrawing> {
        let part = package::resolve_target(sheet_part, &rel.target);
        let drawing = Drawing::parse(&self.pkg.text(&part)?)?;
        let mut images = Vec::new();
        for r in self.rels_of(&part)? {
            if r.kind() != "image" || r.external {
                return Err(WriteError::Template(format!(
                    "绘图 {part} 含不支持的关系 {}",
                    r.kind()
                )));
            }
            let media = package::resolve_target(&part, &r.target);
            let ext = image_ext(&media)
                .ok_or_else(|| WriteError::Template(format!("图片 {media} 不是支持的格式")))?;
            images.push(Image {
                rid: r.id,
                ext,
                data: part_bytes(&self.pkg, &media)?,
            });
        }
        Ok(TemplateDrawing {
            sheet_rid: rel.id,
            drawing,
            images,
        })
    }
}

/// 一张版式模板表及其样式表、主题。
#[derive(Debug, Clone)]
pub struct Template {
    pub sheet: SheetXml,
    pub drawing: Option<TemplateDrawing>,
    pub styles: Vec<u8>,
    pub theme: Option<Vec<u8>>,
}

/// 模板表的绘图部件和它引用的图片（如页脚标志）。
#[derive(Debug, Clone)]
pub struct TemplateDrawing {
    /// 工作表里引用绘图的关系 ID。
    pub sheet_rid: String,
    pub drawing: Drawing,
    pub images: Vec<Image>,
}

/// 绘图引用的一张图片。
#[derive(Debug, Clone)]
pub struct Image {
    pub rid: String,
    /// 小写扩展名，如 `png`。
    pub ext: String,
    pub data: Vec<u8>,
}

impl Template {
    /// 读入模板文件，取第一张表。
    pub fn open(bytes: &[u8]) -> Result<Self> {
        let book = SourceBook::open(bytes)?;
        let first = book
            .sheets()
            .first()
            .ok_or_else(|| WriteError::Template("模板文件没有工作表".into()))?
            .name
            .clone();
        book.template(&first)
    }

    /// 写成只含这张表的模板文件。
    pub fn to_package(&self, sheet_name: &str, layout: &Layout) -> Result<Package> {
        let (images, media) = self.media();
        let drawing = self.drawing.as_ref().map(|d| OutDrawing {
            sheet_rid: d.sheet_rid.clone(),
            xml: d.drawing.to_xml().to_owned(),
            images,
        });
        let sheet = OutSheet {
            name: sheet_name.to_owned(),
            hidden: false,
            xml: self.sheet.to_xml(),
            drawing,
        };
        assemble(
            &[sheet],
            &media,
            &self.styles,
            self.theme.as_deref(),
            &layout.map.print_area,
        )
    }

    /// 模板自带图片的媒体文件名：(关系 ID, 文件名) 与 (文件名, 内容)。
    pub(crate) fn media(&self) -> (ImageRefs, MediaFiles) {
        let mut refs = Vec::new();
        let mut media = Vec::new();
        if let Some(d) = &self.drawing {
            for (k, img) in d.images.iter().enumerate() {
                let name = format!("template{}.{}", k + 1, img.ext);
                refs.push((img.rid.clone(), name.clone()));
                media.push((name, img.data.clone()));
            }
        }
        (refs, media)
    }
}

/// (关系 ID, 媒体文件名)。
pub(crate) type ImageRefs = Vec<(String, String)>;
/// (媒体文件名, 内容)。
pub(crate) type MediaFiles = Vec<(String, Vec<u8>)>;

/// 版式登记的全部受管单元格，按行列排序、去重。
pub fn managed_cells(map: &SheetMap) -> Result<Vec<CellRef>> {
    let mut cells = BTreeSet::new();
    for f in &map.fields {
        cells.insert(CellRef::parse(&f.cell)?);
    }
    for table in [&map.materials, &map.tools, &map.history] {
        for row in table.first_row..table.first_row + table.rows {
            for col in table.groups.iter().flatten() {
                cells.insert(CellRef {
                    row,
                    col: cellref::col_index(&col.column)?,
                });
            }
        }
    }
    Ok(cells.into_iter().collect())
}

/// 从整书中抽出一张工序表做版式模板：受管格清空但保留样式，去掉工序图和标注，
/// 核对勾选框，删掉不再被引用的图片。
///
/// 受管格的样式依次取：本表该格有值时的样式；其他表同一地址有值时最常见的样式；
/// 本表同列其他有值受管格最常见的样式；该格原样式。
/// 工作表绘图里可映射为勾选框的候选形状。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeCandidate {
    pub id: u32,
    pub name: String,
    pub cell: Option<String>,
    pub solid_fill: bool,
}

/// 模板抽取前的勾选框核对结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateShapeReport {
    pub required: Vec<String>,
    pub missing: Vec<String>,
    pub candidates: Vec<ShapeCandidate>,
}

/// 检查工作表的绘图形状与版式登记的勾选框匹配情况。
pub fn inspect_template_shapes(
    book: &SourceBook,
    sheet_name: &str,
    layout: &Layout,
) -> Result<TemplateShapeReport> {
    let t = book.template(sheet_name)?;
    let required: Vec<String> = layout
        .map
        .checkboxes
        .iter()
        .map(|cb| cb.shape.clone())
        .collect();
    let mut missing = Vec::new();
    let mut candidates = Vec::new();
    if let Some(d) = t.drawing.as_ref() {
        let anchors = d.drawing.anchors()?;
        for cb in &layout.map.checkboxes {
            let n = anchors.iter().filter(|a| a.name == cb.shape).count();
            if n != 1 || d.drawing.shape_fill(&cb.shape)?.is_none() {
                missing.push(cb.shape.clone());
            }
        }
        for a in &anchors {
            if a.embeds.is_empty()
                && !a.name.starts_with(PANEL_PREFIX)
                && !a.name.starts_with(CALLOUT_PREFIX)
            {
                candidates.push(ShapeCandidate {
                    id: a.id,
                    name: a.name.clone(),
                    cell: d.drawing.anchor_cell(a),
                    solid_fill: d.drawing.anchor_has_solid_fill(a),
                });
            }
        }
    } else {
        missing.extend(required.iter().cloned());
    }
    Ok(TemplateShapeReport {
        required,
        missing,
        candidates,
    })
}

pub fn extract_template(book: &SourceBook, sheet_name: &str, layout: &Layout) -> Result<Template> {
    extract_template_removing(book, sheet_name, layout, &[], &[])
}

/// 同 [`extract_template`]，另外按工程师指定的 `(形状编号, 版式登记的勾选框名)` 给形状改名，
/// 并删掉编号在 `remove` 里的形状：成品 SOP 的工序图和标注不带 `Panel_`、`Callout_` 前缀时由此去掉。
/// 勾选框仍要各恰好一个且有纯色填充。
pub fn extract_template_removing(
    book: &SourceBook,
    sheet_name: &str,
    layout: &Layout,
    mapping: &[(u32, String)],
    remove: &[u32],
) -> Result<Template> {
    if !book.allows_operation_template(sheet_name) {
        return Err(WriteError::Template("该参考工作表不能作为工序母版".into()));
    }
    let mut t = book.template(sheet_name)?;
    let cells = managed_cells(&layout.map)?;
    let others = book
        .sheets()
        .iter()
        .filter(|s| s.name != sheet_name && book.allows_operation_template(&s.name))
        .map(|s| book.sheet_xml(&s.name))
        .collect::<Result<Vec<_>>>()?;
    let styles: Vec<Option<u32>> = cells
        .iter()
        .map(|&c| fallback_style(&t.sheet, &others, &cells, c))
        .collect();
    for (&c, style) in cells.iter().zip(styles) {
        t.sheet.clear(c, style);
    }

    match t.drawing.as_mut() {
        Some(d) => {
            d.drawing.remove_where(|a| {
                a.name.starts_with(PANEL_PREFIX)
                    || a.name.starts_with(CALLOUT_PREFIX)
                    || remove.contains(&a.id)
            })?;
            if !mapping.is_empty() {
                let mut used_ids = BTreeSet::new();
                let mut used_targets = BTreeSet::new();
                for (id, target) in mapping {
                    if !layout.map.checkboxes.iter().any(|cb| cb.shape == *target) {
                        return Err(WriteError::Template(format!(
                            "映射目标勾选框 {target} 未在版式中登记"
                        )));
                    }
                    if !used_ids.insert(*id) {
                        return Err(WriteError::Template(format!("形状 ID {id} 重复映射")));
                    }
                    if !used_targets.insert(target.as_str()) {
                        return Err(WriteError::Template(format!("勾选框 {target} 被重复映射")));
                    }
                    if !d.drawing.rename_anchor_by_id(*id, target)? {
                        return Err(WriteError::Template(format!("工作表中找不到形状 ID {id}")));
                    }
                }
            }
            let anchors = d.drawing.anchors()?;
            if let Some(a) = anchors.iter().find(|a| {
                a.name.starts_with(CHECKBOX_PREFIX)
                    && !layout.map.checkboxes.iter().any(|cb| cb.shape == a.name)
            }) {
                return Err(WriteError::Template(format!(
                    "勾选框 {} 未在版式中登记",
                    a.name
                )));
            }
            let mut missing_names = Vec::new();
            for cb in &layout.map.checkboxes {
                let n = anchors.iter().filter(|a| a.name == cb.shape).count();
                if n != 1 {
                    missing_names.push(format!("{}（出现 {n} 次）", cb.shape));
                }
            }
            if !missing_names.is_empty() {
                let candidates: Vec<String> = anchors
                    .iter()
                    .filter(|a| a.embeds.is_empty())
                    .take(8)
                    .map(|a| {
                        let cell = d
                            .drawing
                            .anchor_cell(a)
                            .unwrap_or_else(|| "未知位置".into());
                        format!("{}[id={}, {}]", a.name, a.id, cell)
                    })
                    .collect();
                let hint = if candidates.is_empty() {
                    String::new()
                } else {
                    format!(
                        "；当前工作表候选形状：{}。请在界面完成形状映射，或在 Excel/WPS 选择窗格将对应勾选框重命名为登记名后重试",
                        candidates.join("、")
                    )
                };
                return Err(WriteError::Template(format!(
                    "勾选框未满足版式要求（应各恰好一次）：{}{hint}",
                    missing_names.join("、")
                )));
            }
            for cb in &layout.map.checkboxes {
                if d.drawing.shape_fill(&cb.shape)?.is_none() {
                    return Err(WriteError::Template(format!(
                        "勾选框 {} 没有纯色填充",
                        cb.shape
                    )));
                }
            }
            let used: BTreeSet<&str> = anchors
                .iter()
                .flat_map(|a| a.embeds.iter().map(String::as_str))
                .collect();
            d.images.retain(|img| used.contains(img.rid.as_str()));
        }
        None if !layout.map.checkboxes.is_empty() => {
            return Err(WriteError::Template(format!(
                "版式登记了勾选框，但工作表 {sheet_name} 没有绘图"
            )));
        }
        None => {}
    }
    Ok(t)
}

fn fallback_style(
    sheet: &SheetXml,
    others: &[SheetXml],
    cells: &[CellRef],
    at: CellRef,
) -> Option<u32> {
    if sheet.has_value(at) {
        return sheet.style(at);
    }
    let from_others = most_common(
        others
            .iter()
            .filter(|o| o.has_value(at))
            .map(|o| o.style(at)),
    );
    if let Some(style) = from_others {
        return style;
    }
    let same_column = most_common(
        cells
            .iter()
            .filter(|c| c.col == at.col && c.row != at.row && sheet.has_value(**c))
            .map(|c| sheet.style(*c)),
    );
    same_column.unwrap_or_else(|| sheet.style(at))
}

/// 出现次数最多的值；次数相同取较小者。没有值时返回 `None`。
fn most_common(values: impl Iterator<Item = Option<u32>>) -> Option<Option<u32>> {
    let mut counts: BTreeMap<Option<u32>, usize> = BTreeMap::new();
    for v in values {
        *counts.entry(v).or_default() += 1;
    }
    let best = counts.values().copied().max()?;
    counts.into_iter().find(|(_, n)| *n == best).map(|(v, _)| v)
}

/// 要写出的一张表。
#[derive(Debug, Clone)]
pub(crate) struct OutSheet {
    pub name: String,
    pub hidden: bool,
    pub xml: String,
    pub drawing: Option<OutDrawing>,
}

#[derive(Debug, Clone)]
pub(crate) struct OutDrawing {
    pub sheet_rid: String,
    pub xml: String,
    /// (关系 ID, `xl/media/` 下的文件名)。
    pub images: Vec<(String, String)>,
}

/// 把若干张表组装成工作簿：每张表一个工作表部件和绘图部件，共用样式表、主题和媒体，
/// 并为每张表登记打印区域。
pub(crate) fn assemble(
    sheets: &[OutSheet],
    media: &[(String, Vec<u8>)],
    styles: &[u8],
    theme: Option<&[u8]>,
    print_area: &str,
) -> Result<Package> {
    check_sheet_names(sheets)?;
    let (a, b) = cellref::parse_range(print_area)?;
    let area = format!("{}:{}", a.absolute(), b.absolute());
    let active = sheets.iter().position(|s| !s.hidden).unwrap_or(0);

    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    let mut overrides: Vec<(String, &str)> = vec![
        (
            "xl/workbook.xml".into(),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
        ),
        (
            "xl/styles.xml".into(),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml",
        ),
    ];
    let mut wb_rels = Vec::new();
    let mut sheet_tags = String::new();
    let mut names = String::new();
    for (i, s) in sheets.iter().enumerate() {
        let n = i + 1;
        let part = format!("xl/worksheets/sheet{n}.xml");
        parts.push((part.clone(), s.xml.clone().into_bytes()));
        overrides.push((part.clone(), CT_SHEET));
        if let Some(d) = &s.drawing {
            let dpart = format!("xl/drawings/drawing{n}.xml");
            let sheet_rels = [Relationship {
                id: d.sheet_rid.clone(),
                rel_type: format!("{REL}drawing"),
                target: format!("../drawings/drawing{n}.xml"),
                external: false,
            }];
            parts.push((
                package::rels_path(&part),
                package::write_rels(&sheet_rels).into_bytes(),
            ));
            parts.push((dpart.clone(), d.xml.clone().into_bytes()));
            let image_rels: Vec<Relationship> = d
                .images
                .iter()
                .map(|(rid, file)| Relationship {
                    id: rid.clone(),
                    rel_type: format!("{REL}image"),
                    target: format!("../media/{file}"),
                    external: false,
                })
                .collect();
            if !image_rels.is_empty() {
                parts.push((
                    package::rels_path(&dpart),
                    package::write_rels(&image_rels).into_bytes(),
                ));
            }
            overrides.push((dpart, CT_DRAWING));
        }
        wb_rels.push(Relationship {
            id: format!("rId{n}"),
            rel_type: format!("{REL}worksheet"),
            target: format!("worksheets/sheet{n}.xml"),
            external: false,
        });
        sheet_tags.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{n}\"{} r:id=\"rId{n}\"/>",
            xml::escape_attr(&s.name),
            if s.hidden { " state=\"hidden\"" } else { "" }
        ));
        let reference = format!("'{}'!{area}", s.name.replace('\'', "''"));
        names.push_str(&format!(
            "<definedName name=\"_xlnm.Print_Area\" localSheetId=\"{i}\">{}</definedName>",
            xml::escape_text(&reference)
        ));
    }
    let next = sheets.len() + 1;
    wb_rels.push(Relationship {
        id: format!("rId{next}"),
        rel_type: format!("{REL}styles"),
        target: "styles.xml".into(),
        external: false,
    });
    if theme.is_some() {
        wb_rels.push(Relationship {
            id: format!("rId{}", next + 1),
            rel_type: format!("{REL}theme"),
            target: "theme/theme1.xml".into(),
            external: false,
        });
        overrides.push((
            "xl/theme/theme1.xml".into(),
            "application/vnd.openxmlformats-officedocument.theme+xml",
        ));
    }

    let workbook = format!(
        "{XML_DECL}<workbook xmlns=\"{NS_MAIN}\" xmlns:r=\"{}\"><bookViews><workbookView activeTab=\"{active}\"/></bookViews><sheets>{sheet_tags}</sheets><definedNames>{names}</definedNames><calcPr calcId=\"124519\" fullCalcOnLoad=\"1\"/></workbook>",
        REL.trim_end_matches('/')
    );
    let root_rels = [Relationship {
        id: "rId1".into(),
        rel_type: format!("{REL}officeDocument"),
        target: "xl/workbook.xml".into(),
        external: false,
    }];

    let mut pkg = Package::new();
    pkg.set(
        "[Content_Types].xml",
        content_types(&overrides).into_bytes(),
    );
    pkg.set("_rels/.rels", package::write_rels(&root_rels).into_bytes());
    pkg.set("xl/workbook.xml", workbook.into_bytes());
    pkg.set(
        "xl/_rels/workbook.xml.rels",
        package::write_rels(&wb_rels).into_bytes(),
    );
    pkg.set("xl/styles.xml", styles.to_vec());
    if let Some(theme) = theme {
        pkg.set("xl/theme/theme1.xml", theme.to_vec());
    }
    for (name, data) in parts {
        pkg.set(name, data);
    }
    for (file, data) in media {
        pkg.set(format!("xl/media/{file}"), data.clone());
    }
    Ok(pkg)
}

fn content_types(overrides: &[(String, &str)]) -> String {
    let mut s = format!(
        "{XML_DECL}<Types xmlns=\"{NS_CT}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>"
    );
    for (ext, ct) in IMAGE_TYPES {
        s.push_str(&format!(
            "<Default Extension=\"{ext}\" ContentType=\"{ct}\"/>"
        ));
    }
    for (part, ct) in overrides {
        s.push_str(&format!(
            "<Override PartName=\"/{}\" ContentType=\"{ct}\"/>",
            xml::escape_attr(part)
        ));
    }
    s.push_str("</Types>");
    s
}

fn check_sheet_names(sheets: &[OutSheet]) -> Result<()> {
    if !sheets.iter().any(|s| !s.hidden) {
        return Err(WriteError::InvalidPage("工作簿至少要有一张可见的表".into()));
    }
    let mut seen = BTreeSet::new();
    for s in sheets {
        let n = s.name.chars().count();
        let bad = n == 0
            || n > 31
            || s.name.contains(['[', ']', ':', '*', '?', '/', '\\'])
            || s.name.starts_with('\'')
            || s.name.ends_with('\'');
        if bad {
            return Err(WriteError::InvalidPage(format!(
                "表名“{}”不合法：长度 1–31，不能含 []:*?/\\，不能以单引号开头或结尾",
                s.name
            )));
        }
        if !seen.insert(s.name.to_lowercase()) {
            return Err(WriteError::InvalidPage(format!("表名“{}”重复", s.name)));
        }
    }
    Ok(())
}

/// 图片扩展名（小写），不支持的格式返回 `None`。
pub(crate) fn image_ext(name: &str) -> Option<String> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    IMAGE_TYPES.iter().any(|(e, _)| *e == ext).then_some(ext)
}

fn part_bytes(pkg: &Package, name: &str) -> Result<Vec<u8>> {
    pkg.get(name)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| WriteError::MissingPart(name.to_owned()))
}

/// 工作簿 `definedNames` 里各表的 `_xlnm.Print_Area`，按 `localSheetId` 对到表名。
fn print_areas(wb: &str, sheets: &[SheetEntry]) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let root = xml::root(wb)?;
    let Some(inner) = root.inner else {
        return Ok(out);
    };
    let Some(names) = xml::child(wb, inner, "definedNames")? else {
        return Ok(out);
    };
    for el in xml::children(wb, names.inner.clone().unwrap_or(0..0))? {
        if el.attr("name").as_deref() != Some("_xlnm.Print_Area") {
            continue;
        }
        let Some(sheet) = el
            .attr("localSheetId")
            .and_then(|v| v.parse::<usize>().ok())
            .and_then(|i| sheets.get(i))
        else {
            continue;
        };
        let raw = xml::unescape(xml::inner_text(wb, &el))?;
        if let Some(area) = first_area(&raw) {
            out.insert(sheet.name.clone(), area);
        }
    }
    Ok(out)
}

/// 只接受表局部的字面命名常量，不求值，也不通过页签或内容猜工艺。
fn reference_roles(
    wb: &str,
    sheets: &[SheetEntry],
) -> Result<BTreeMap<String, ReferenceSheetClassification>> {
    use ReferenceSheetClassification::{Declared, InvalidDeclaration};
    let mut out = BTreeMap::new();
    let Some(inner) = xml::root(wb)?.inner else {
        return Ok(out);
    };
    let Some(names) = xml::child(wb, inner, "definedNames")? else {
        return Ok(out);
    };
    for name in xml::children(wb, names.inner.unwrap_or(0..0))? {
        if name.local() != "definedName"
            || !name
                .attr("name")
                .is_some_and(|v| v.eq_ignore_ascii_case("SOP_SheetRole"))
        {
            continue;
        }
        let Some(sheet) = name
            .attr("localSheetId")
            .and_then(|v| v.parse::<usize>().ok())
            .and_then(|i| sheets.get(i))
        else {
            continue;
        };
        let raw = xml::unescape(xml::inner_text(wb, &name)).ok();
        let kind = match raw.as_deref().map(str::trim) {
            Some("\"cover\"") => Some(SheetKind::Cover),
            Some("\"contents\"") => Some(SheetKind::Contents),
            Some("\"productionFlow\"") => Some(SheetKind::FlowChart),
            Some("\"repairFlow\"") => Some(SheetKind::RepairFlow),
            Some("\"operation\"") => Some(SheetKind::Operation),
            Some("\"continuation\"") => Some(SheetKind::Continuation),
            _ => None,
        };
        out.entry(sheet.name.clone())
            .and_modify(|value| *value = InvalidDeclaration)
            .or_insert(kind.map_or(InvalidDeclaration, |sheet_kind| Declared { sheet_kind }));
    }
    Ok(out)
}

/// `'表 1'!$A$1:$AD$47` 或多段 `表!$A$1:$H$12,表!$A$20:$H$30` 的第一段区域。
fn first_area(raw: &str) -> Option<String> {
    let rest = match raw.strip_prefix('\'') {
        Some(quoted) => quoted.find("'!").and_then(|i| quoted.get(i + 2..))?,
        None => raw.split_once('!').map_or(raw, |(_, r)| r),
    };
    let area = rest.split(',').next()?.replace('$', "");
    cellref::parse_range(&area).ok()?;
    Some(area)
}

/// 读出共享字符串表：每个 `si` 的内容原文和文字。
fn shared_strings(text: &str) -> Result<(Vec<String>, Vec<String>)> {
    let root = xml::root(text)?;
    let mut raw = Vec::new();
    let mut plain = Vec::new();
    if let Some(inner) = root.inner {
        for si in xml::children(text, inner)?
            .into_iter()
            .filter(|e| e.local() == "si")
        {
            let range = si.inner.unwrap_or(0..0);
            raw.push(text.get(range.clone()).unwrap_or("").to_owned());
            plain.push(xml::rich_text(text, range)?);
        }
    }
    Ok((raw, plain))
}

/// 删掉某类元素开始标签里满足条件的属性。
fn strip_attrs(text: &mut String, local: &str, drop: impl Fn(&str) -> bool) -> Result<()> {
    for el in xml::elements(text, local)?.into_iter().rev() {
        if !el.attrs.iter().any(|(k, _)| drop(k)) {
            continue;
        }
        let attrs: Vec<(String, String)> =
            el.attrs.iter().filter(|(k, _)| !drop(k)).cloned().collect();
        let tag = xml::start_tag(&el.name, &attrs, el.inner.is_none());
        text.replace_range(el.start_tag, &tag);
    }
    Ok(())
}
