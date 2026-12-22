//! 导入项目的结构缺项，以及从实际工作表读到的草稿标识。

use sop_model::{
    DRAFT_LABEL, FieldRef, Finding, HeaderField, HeaderFlag, Layout, Page, PhysicalSheetKind,
    Project, Severity, SheetField, Source, SourceKind, TextSection,
};

use crate::error::Result;
use crate::expect::field_cell;
use crate::read;
use crate::rules::issue_id;
use crate::workbook::Sheet;

const STEPS: FieldRef = FieldRef::Text {
    section: TextSection::Steps,
    index: None,
};

/// 从原始导入发现与当前配方重算。工序状态可随复审变动，不是作者裁定的依据。
pub fn recipe_draft_findings(
    project: &Project,
    pages: &[Page],
    imported: &[Finding],
) -> Vec<Finding> {
    let mut out = Vec::new();
    for op in &project.route {
        let own: Vec<_> = pages.iter().filter(|p| p.operation_id == op.id).collect();
        let target = FieldRef::Operation {
            operation_id: op.id.clone(),
        };
        let kind_id = format!("operation:{}:kind", op.code);
        let undecided_kind = imported.iter().find(|f| f.id == kind_id).filter(|_| {
            !own.iter().flat_map(|p| &p.overrides).any(|o| {
                o.field == target
                    && o.basis.kind == SourceKind::Engineer
                    && !o.after.trim().is_empty()
            })
        });
        let no_steps = !own.iter().any(|p| has_steps(p));
        let no_materials = !op.no_new_material && own.iter().all(|p| p.materials.is_empty());
        for page in &own {
            if let Some(finding) = undecided_kind {
                out.push(Finding {
                    page_id: Some(page.id.clone()),
                    ..finding.clone()
                });
            }
            if no_steps {
                out.push(missing(page, "steps", STEPS, "工序未填写作业步骤"));
            }
            if no_materials {
                out.push(Finding {
                    id: format!("operation:{}:materials", op.code),
                    ..missing(
                        page,
                        "materials",
                        target.clone(),
                        "工序未分料，也未裁定无新增投料",
                    )
                });
            }
            for (flag, header, key, message) in [
                (HeaderFlag::Hsf, HeaderField::Hsf, "hsf", "HSF 要求未裁定"),
                (
                    HeaderFlag::Esd,
                    HeaderField::Esd,
                    "esd",
                    "静电防护要求未裁定",
                ),
            ] {
                if !page.protection_decided(flag) {
                    out.push(missing(
                        page,
                        key,
                        FieldRef::Header { field: header },
                        message,
                    ));
                }
            }
        }
        if own.is_empty() {
            out.push(Finding {
                id: format!("operation:{}:pages", op.code),
                severity: Severity::Review,
                page_id: None,
                target,
                message: format!("工序 {} 缺少作业页", op.code),
                expected: None,
                actual: None,
                sources: Vec::new(),
            });
        }
    }
    out
}

fn has_steps(page: &Page) -> bool {
    page.steps.iter().any(|s| !s.trim().is_empty())
}

pub(crate) fn sheet_findings(
    layout: &Layout,
    page: &Page,
    sheet: &Sheet,
    ingested: bool,
    kind: PhysicalSheetKind,
) -> Result<Vec<Finding>> {
    let mut out = Vec::new();
    if let Some(at) = field_cell(layout, SheetField::OperationName)?
        && read::cell(sheet, at).trim_start().starts_with(DRAFT_LABEL)
    {
        let mut finding = missing(
            page,
            "marker",
            FieldRef::Header {
                field: HeaderField::OperationName,
            },
            "工作表标有草稿，不得放行",
        );
        finding.actual = Some(DRAFT_LABEL.to_owned());
        if kind != PhysicalSheetKind::Primary {
            finding.id = issue_id(page, kind, "draft:marker");
            finding.sources.push(Source {
                kind: SourceKind::ControlledSop,
                reference: format!("{}!{at}", page.sheet_name),
                note: None,
            });
        }
        out.push(finding);
    }
    if ingested && kind == PhysicalSheetKind::Primary {
        match field_cell(layout, SheetField::Steps)? {
            None => out.push(missing(
                page,
                "layout-steps",
                STEPS,
                "版式没有指认作业步骤格，不能放行",
            )),
            Some(at) if has_steps(page) && read::cell(sheet, at).trim().is_empty() => {
                out.push(missing(page, "file-steps", STEPS, "工作表没有作业步骤"));
            }
            Some(_) => {}
        }
    }
    Ok(out)
}

fn missing(page: &Page, key: &str, target: FieldRef, message: &str) -> Finding {
    Finding {
        id: format!("{}:draft:{key}", page.id),
        severity: Severity::Review,
        page_id: Some(page.id.clone()),
        target,
        message: message.to_owned(),
        expected: None,
        actual: None,
        sources: Vec::new(),
    }
}
