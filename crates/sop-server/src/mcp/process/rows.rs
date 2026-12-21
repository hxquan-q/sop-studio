//! 合并单元格只在真实范围内参与匹配。返回原始格号，不把空白行当成上一行的延续。

use super::*;

pub(super) fn sheet_name<'a>(book: &'a Workbook, requested: &str) -> ApiResult<&'a str> {
    let names = book.sheet_names();
    if let Some(name) = names.iter().find(|n| **n == requested) {
        return Ok(name);
    }
    let mut matches = names.into_iter().filter(|s| s.trim() == requested.trim());
    match (matches.next(), matches.next()) {
        (Some(name), None) => Ok(name),
        _ => Err(invalid("工作表不存在或同名，请照抄目录中的 sheet")),
    }
}

pub(super) fn header(sheet: &Sheet) -> Option<&'static str> {
    let mut rows = BTreeMap::<_, Vec<_>>::new();
    for (at, v) in sheet.cells.iter().take_while(|(at, _)| at.row <= 16) {
        rows.entry(at.row).or_default().push(v.as_str());
    }
    rows.into_values()
        .find_map(|r| sop_store::process_header(r.into_iter()))
}

pub(super) fn cover(sheet: &Sheet, filename: &str) -> Value {
    let mut doc = json!({"sheet":sheet.name});
    for (at, value) in &sheet.cells {
        let label: String = value
            .chars()
            .filter(|c| !c.is_whitespace() && !matches!(c, '：' | ':'))
            .collect();
        let key = match label.as_str() {
            "文件编号" => "number",
            "版本" | "版本号" => "version",
            _ => continue,
        };
        if let Some((cell, text)) = sheet
            .cells
            .range((std::ops::Bound::Excluded(at), std::ops::Bound::Unbounded))
            .next()
            && cell.row == at.row
        {
            if !doc[key].is_null()
                || (key == "version"
                    && matches!(text.trim(), "说明" | "修订内容" | "修订说明" | "更改说明"))
            {
                continue;
            }
            doc[key] = json!({"cell":cell.to_string(),"text":text});
            if key == "version" {
                let file = filename.rsplit('/').next().unwrap_or_default();
                let stem = file
                    .rsplit_once('.')
                    .filter(|(_, ext)| ext.eq_ignore_ascii_case("xlsx"))
                    .map_or(file, |(stem, _)| stem);
                let version = stem
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                    .find(|s| {
                        s.starts_with(['V', 'v'])
                            && s.contains('.')
                            && s[1..]
                                .split('.')
                                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                    });
                if let Some(version) = version {
                    doc["filenameVersion"] = json!(version);
                    doc["versionMismatch"] = json!(!version.eq_ignore_ascii_case(text.trim()));
                }
            }
        }
    }
    doc
}

struct Table<'a> {
    sheet: &'a Sheet,
    merges: BTreeMap<CellRef, (CellRef, &'a str)>,
}

impl<'a> Table<'a> {
    fn new(sheet: &'a Sheet) -> ApiResult<Self> {
        let mut merges = BTreeMap::new();
        for range in &sheet.merges {
            let (a, b) = parse_range(range).map_err(invalid)?;
            if a.row > b.row || a.col > b.col || merges.insert(a, (b, range.as_str())).is_some() {
                return Err(invalid("合并区域无效或重复"));
            }
        }
        Ok(Self { sheet, merges })
    }

    fn at(&self, row: u32) -> BTreeMap<CellRef, &'a str> {
        let mut cells = BTreeMap::new();
        for (at, v) in self
            .sheet
            .cells
            .range(CellRef { row, col: 0 }..=CellRef { row, col: u32::MAX })
        {
            cells.insert(*at, v.as_str());
        }
        for (start, (end, _)) in &self.merges {
            if start.row < row
                && end.row >= row
                && let Some(text) = self.sheet.cells.get(start)
            {
                cells.insert(*start, text);
            }
        }
        cells
    }

    fn render(&self, at: CellRef, text: &str) -> Value {
        let mut cell = json!({"cell":at.to_string(),"text":text});
        if let Some((_, range)) = self.merges.get(&at) {
            cell["range"] = json!(range);
        }
        if self.sheet.row_hidden(at.row) {
            cell["hiddenRow"] = json!(true);
        }
        cell
    }

    fn row(&self, row: u32, cells: BTreeMap<CellRef, &str>) -> Value {
        let cells: Vec<_> = cells
            .into_iter()
            .map(|(at, text)| self.render(at, text))
            .collect();
        json!({"sheet":self.sheet.name,"hiddenSheet":self.sheet.hidden,"row":row,"hiddenRow":self.sheet.row_hidden(row),"cells":cells})
    }
}

fn normalized(s: &str) -> String {
    s.to_lowercase()
        .replace(['×', '*'], "x")
        .split_whitespace()
        .collect()
}

pub(super) fn search(
    book: &Workbook,
    selected: Option<&str>,
    query: String,
    offset: usize,
) -> ApiResult<Value> {
    let words: Vec<_> = query.split_whitespace().map(normalized).collect();
    if words.is_empty() || words.len() > 16 || query.len() > 512 {
        return Err(invalid("请提供 1–16 个关键词，总长度不超过 512 字节"));
    }
    let mut total = 0;
    let mut used = 0;
    let mut items = Vec::new();
    let mut full = false;
    for name in book
        .sheet_names()
        .into_iter()
        .filter(|n| selected.is_none_or(|s| s == *n))
    {
        let sheet = book.table(name).map_err(invalid)?;
        let table = Table::new(&sheet)?;
        let title = normalized(name);
        let mut previous = None;
        for at in sheet.cells.keys() {
            if previous == Some(at.row) {
                continue;
            }
            previous = Some(at.row);
            let cells = table.at(at.row);
            let texts: Vec<_> = cells.values().map(|v| normalized(v)).collect();
            if !words
                .iter()
                .all(|w| title.contains(w) || texts.iter().any(|v| v.contains(w)))
            {
                continue;
            }
            total += 1;
            if total <= offset || full {
                continue;
            }
            let mut item = table.row(at.row, cells);
            let mut size = item.to_string().len();
            if size > PAGE_BYTES {
                item = json!({"sheet":name,"row":at.row,"detailOmitted":"rowTooLarge"});
                size = item.to_string().len();
            }
            if used + size > PAGE_BYTES {
                full = true;
                continue;
            }
            items.push(item);
            used += size;
        }
    }
    let end = offset + items.len();
    Ok(
        json!({"items":items,"offset":offset,"query":query,"total":total,"next":(end<total).then_some(end)}),
    )
}

pub(super) fn evidence(book: &Workbook, name: &str, cell: &str, offset: usize) -> ApiResult<Value> {
    let at = CellRef::parse(cell).map_err(invalid)?;
    let sheet = book.table(name).map_err(invalid)?;
    let table = Table::new(&sheet)?;
    let mut targets = table.merges.iter().filter(|(a, (b, _))| {
        (a.row..=b.row).contains(&at.row) && (a.col..=b.col).contains(&at.col)
    });
    let origin = targets.next().map_or(at, |(a, _)| *a);
    if targets.next().is_some() {
        return Err(invalid("该单元格落在多个合并区，无法唯一定位"));
    }
    let text = sheet
        .cells
        .get(&origin)
        .ok_or_else(|| invalid("该单元格没有可读原文"))?;
    let mut rows = Vec::new();
    for row in at.row.saturating_sub(1).max(1)..=at.row.saturating_add(1) {
        let values = table.at(row);
        if values.is_empty() {
            continue;
        }
        let item = table.row(row, values);
        if item.to_string().len() > PAGE_BYTES / 2 {
            rows.push(json!({"row":row,"detailOmitted":"rowTooLarge"}));
        } else {
            rows.push(item);
        }
    }
    let mut page = chunk(rows, offset);
    page["sheet"] = json!(name);
    page["requestedCell"] = json!(at.to_string());
    page["source"] = table.render(origin, text);
    if sheet.column_hidden(origin.col) {
        page["source"]["hiddenColumn"] = json!(true);
    }
    if sheet.has_formula(origin) {
        page["source"]["formula"] = json!(true);
    }
    if at != origin {
        if sheet.column_hidden(at.col) {
            page["requestedHiddenColumn"] = json!(true);
        }
        if sheet.has_formula(at) {
            page["requestedFormula"] = json!(true);
        }
    }
    Ok(page)
}
