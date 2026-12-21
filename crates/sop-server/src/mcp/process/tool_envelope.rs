use super::*;

pub(in crate::mcp) fn schema() -> Value {
    object(
        json!({
            "path":text("process_standards 中的 XLSX 或 ZIP 原件路径"),
            "member":text("ZIP 内的完整工作簿名，独立 XLSX 不传"),
            "sha256":text("process_standards 返回的原件摘要"),
            "sheet":text("工作表名"),
            "cell":text("完整标注工具或套筒外径和检查长度的原格，如 A3，原文如“工具外径=8 mm，检查长度=50 mm”")
        }),
        &["path", "sha256", "sheet", "cell"],
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::mcp) struct Reference {
    path: String,
    member: Option<String>,
    sha256: String,
    sheet: String,
    cell: String,
}

pub(in crate::mcp) struct Envelope {
    pub diameter_mm: f64,
    pub length_mm: f64,
    pub evidence: Value,
    root: PathBuf,
}

fn project_root(app: &AppState, ctx: &Ctx) -> ApiResult<PathBuf> {
    let store = app
        .store
        .lock()
        .map_err(|_| ApiError::internal("项目存储不可用"))?;
    Ok(originals::text_root(&store, ctx)?)
}

pub(in crate::mcp) fn load(app: &AppState, ctx: &Ctx, reference: Reference) -> ApiResult<Envelope> {
    let root = project_root(app, ctx)?;
    let args = Args {
        path: Some(reference.path),
        member: reference.member,
        sha256: Some(reference.sha256),
        sheet: Some(reference.sheet),
        cell: Some(reference.cell),
        query: None,
        offset: 0,
        book_offset: None,
    };
    let evidence = read(&root, args, false, true)?;
    from_evidence(root, evidence)
}

pub(in crate::mcp) fn verify(app: &AppState, ctx: &Ctx, envelope: &Envelope) -> ApiResult<()> {
    verify_source(&envelope.root, &envelope.evidence)?;
    if project_root(app, ctx)? != envelope.root {
        return Err(StoreError::Conflict("项目文件夹已变更".into()).into());
    }
    Ok(())
}

fn from_evidence(root: PathBuf, mut evidence: Value) -> ApiResult<Envelope> {
    if evidence["document"]["versionMismatch"] == true {
        return Err(invalid("工具包络原件的文件名与封面版本不一致"));
    }
    let requested = evidence["requestedCell"]
        .as_str()
        .ok_or_else(|| invalid("缺少工具包络原格地址"))?;
    let at = CellRef::parse(requested).map_err(invalid)?;
    let row = evidence["items"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["row"] == at.row));
    if evidence["source"]["formula"] == true || evidence["requestedFormula"] == true {
        return Err(invalid("工具包络须直接填写在原格中，不能使用公式缓存值"));
    }
    if evidence["source"]["hiddenRow"] == true
        || evidence["source"]["hiddenColumn"] == true
        || evidence["requestedHiddenColumn"] == true
        || row.is_none_or(|r| {
            r["hiddenSheet"] != false || r["hiddenRow"] != false || !r["detailOmitted"].is_null()
        })
    {
        return Err(invalid(
            "工具包络的工作表、原格和请求格所在的行列均须可见且可核对",
        ));
    }
    let (diameter_mm, length_mm) = evidence["source"]["text"]
        .as_str()
        .and_then(dimensions)
        .ok_or_else(|| {
            invalid("原格须完整标注工具或套筒外径和检查长度，如“工具外径=8 mm，检查长度=50 mm”，均须大于 0 且不超过 10000 mm")
        })?;
    if let Some(fields) = evidence.as_object_mut() {
        fields.retain(|key, _| {
            matches!(
                key.as_str(),
                "path"
                    | "member"
                    | "sha256"
                    | "memberSha256"
                    | "sheet"
                    | "requestedCell"
                    | "source"
            )
        });
    }
    Ok(Envelope {
        diameter_mm,
        length_mm,
        evidence,
        root,
    })
}

fn dimensions(text: &str) -> Option<(f64, f64)> {
    let (diameter, length) = text.split_once(['，', ',', '；', ';'])?;
    let (tool, diameter) = diameter.split_once('=')?;
    let (label, length) = length.split_once('=')?;
    if !matches!(tool.trim(), "工具外径" | "套筒外径") || label.trim() != "检查长度" {
        return None;
    }
    Some((millimeters(diameter)?, millimeters(length)?))
}

fn millimeters(value: &str) -> Option<f64> {
    let number = value.trim().strip_suffix("mm")?.trim_end();
    if !number
        .split('.')
        .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let mm = number.parse::<f64>().ok()?;
    (mm > 0.0 && mm <= 10000.0).then_some(mm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(text: &str) -> Value {
        json!({
            "path":"standards.zip", "member":"tools.xlsx", "sha256":"outer", "memberSha256":"inner",
            "sheet":"工具", "requestedCell":"A3", "source":{"cell":"A2","range":"A2:A3","text":text},
            "items":[{"row":3,"hiddenSheet":false,"hiddenRow":false}], "document":{"versionMismatch":false}
        })
    }

    #[test]
    fn reads_only_the_referenced_cell_and_keeps_its_location() -> ApiResult<()> {
        for (text, diameter, length) in [
            ("工具外径=8 mm，检查长度=50 mm", 8.0, 50.0),
            ("套筒外径=8.5mm；检查长度=10000mm", 8.5, 10000.0),
        ] {
            let envelope = from_evidence(PathBuf::new(), merged(text))?;
            assert_eq!(
                (envelope.diameter_mm, envelope.length_mm),
                (diameter, length)
            );
            assert_eq!(envelope.evidence["source"]["cell"], "A2");
            assert_eq!(envelope.evidence["source"]["text"], text);
            assert_eq!(envelope.evidence["requestedCell"], "A3");
            assert_eq!(envelope.evidence["memberSha256"], "inner");
            assert!(envelope.evidence.get("items").is_none());
            assert!(envelope.evidence.get("document").is_none());
        }
        Ok(())
    }

    #[test]
    fn requires_visible_literal_at_both_ends_of_a_cell_reference() -> ApiResult<()> {
        use sop_writer::{Package, office};

        let bytes = office::write_xlsx(&[office::Sheet {
            name: "工具".into(),
            rows: vec![],
        }])
        .map_err(invalid)?;
        let mut package = Package::from_bytes(&bytes).map_err(invalid)?;
        let text = "工具外径=8 mm，检查长度=50 mm";
        let xml = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
            <cols><col min="2" max="3" hidden="true"/><col min="6" max="6" width="0"/></cols>
            <sheetData>
              <row r="1"><c r="A1" t="inlineStr"><is><t>{text}</t></is></c></row>
              <row r="2"><c r="B2" t="inlineStr"><is><t>{text}</t></is></c></row>
              <row r="3"><c r="D3" t="str"><f>"other"</f><v>{text}</v></c></row>
              <row r="4"><c r="D4" t="inlineStr"><is><t>{text}</t></is></c>
                         <c r="E4"><f t="shared" si="0"/></c></row>
              <row r="5"><c r="F5" t="inlineStr"><is><t>{text}</t></is></c></row>
              <row r="6"><c r="A6" t="str"><f t="array" ref="A6:A7">B6:B7</f><v>x</v></c></row>
              <row r="7"><c r="A7" t="str"><v>{text}</v></c></row>
            </sheetData>
            <mergeCells><mergeCell ref="A1:D1"/><mergeCell ref="B2:D2"/>
              <mergeCell ref="D3:E3"/><mergeCell ref="D4:E4"/></mergeCells>
            </worksheet>"#
        );
        package.set("xl/worksheets/sheet1.xml", xml.into_bytes());
        let book = open(&package.to_bytes().map_err(invalid)?)?;
        let evidence = |at: &str| rows::evidence(&book, "工具", at, 0);
        let visible = from_evidence(PathBuf::new(), evidence("D1")?)?;
        assert_eq!((visible.diameter_mm, visible.length_mm), (8.0, 50.0));
        for at in ["C1", "B2", "D2", "D3", "E3", "E4", "F5", "A7"] {
            let page = evidence(at)?;
            assert_eq!(page["source"]["text"], text, "{at}");
            assert!(from_evidence(PathBuf::new(), page).is_err(), "{at}");
        }
        Ok(())
    }

    #[test]
    fn rejects_unverified_and_ambiguous_dimensions() {
        let valid = merged("套筒外径=8mm；检查长度=50mm");
        let mut hidden = valid.clone();
        hidden["source"]["hiddenRow"] = json!(true);
        assert!(from_evidence(PathBuf::new(), hidden).is_err());
        let mut conflict = valid.clone();
        conflict["document"]["versionMismatch"] = json!(true);
        assert!(from_evidence(PathBuf::new(), conflict).is_err());
        for key in ["hiddenSheet", "hiddenRow", "detailOmitted"] {
            let mut evidence = valid.clone();
            evidence["items"][0][key] = json!(true);
            assert!(from_evidence(PathBuf::new(), evidence).is_err(), "{key}");
        }
        for text in [
            "非工具外径=8mm，检查长度=50mm",
            "工具外径>=8mm，检查长度=50mm",
            "工具外径=8cm，检查长度=50mm",
            "工具外径=8mm，检查长度=50",
            "工具外径=8mm，检查长度=50mm或60mm",
            "工具外径=8mm，检查长度=50mm，检查长度=60mm",
            "工具外径=0mm，检查长度=50mm",
            "工具外径=8mm，检查长度=10001mm",
        ] {
            assert!(
                from_evidence(PathBuf::new(), merged(text)).is_err(),
                "{text}"
            );
        }
        assert!(
            parse::<Reference>(json!({
                "path":"tools.xlsx","sha256":"outer","sheet":"工具","cell":"A3","diameterMm":8
            }))
            .is_err()
        );
    }
}
