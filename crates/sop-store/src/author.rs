//! 工程师确认导入项目的工序配方；出表仍走通常的修订生成和复审。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use sop_model::{
    Actor, FieldOverride, FieldRef, HeaderField, MaterialLine, MaterialRole, OperationKind, Page,
    Parameter, Project, Quantity, Source, SourceKind, TextSection, WorkState,
};
use ts_rs::TS;

use crate::create::IngestRecord;
use crate::edit::field_value;
use crate::error::{Result, StoreError};
use crate::store::{Store, save_page, save_project};

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct RecipeUpdate {
    pub by: String,
    /// 编辑时读到的页面版本；页面已被别人改过时拒绝保存。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<u64>,
    /// 工序类别、防护和步骤的依据，如已受控文件的名称与工作表。
    pub basis: String,
    pub kind: OperationKind,
    pub hsf: bool,
    pub esd: bool,
    pub no_new_material: bool,
    pub steps: Vec<String>,
    pub materials: Vec<RecipeMaterial>,
    pub parameters: Vec<Parameter>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export, optional_fields)]
pub enum RecipeMaterial {
    Bom {
        bom_row: u32,
        /// 生产物料清单之外的物料表名，如调试物料单；不填即生产物料清单。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// 本工序用量的数据来源是工艺证据，不能用整机 BOM 代填。
        quantity: Quantity,
        basis: Source,
    },
    Restated {
        operation_id: String,
        name: String,
        count: u32,
        basis: Source,
    },
}

impl Store {
    pub fn save_recipe(&mut self, id: &str, page_id: &str, update: RecipeUpdate) -> Result<Page> {
        let writer = Actor::Engineer {
            name: Some(update.by.trim().to_owned()),
        };
        let base = update.base_version;
        let (project, page) = self.prepare_recipe(id, page_id, update)?;
        let tx = self.db.transaction()?;
        save_page(&tx, id, &page, &writer, None, base)?;
        save_project(&tx, &project)?;
        tx.commit()?;
        Ok(page)
    }

    /// 按保存时的同一套规则核对配方并返回将得到的页面，不写库。
    /// Agent 的配方草案登记前先过这一关。
    pub fn check_recipe(&self, id: &str, page_id: &str, update: RecipeUpdate) -> Result<Page> {
        self.prepare_recipe(id, page_id, update)
            .map(|(_, page)| page)
    }

    fn prepare_recipe(
        &self,
        id: &str,
        page_id: &str,
        update: RecipeUpdate,
    ) -> Result<(Project, Page)> {
        let by = required(&update.by, "工程师姓名")?;
        let basis = required(&update.basis, "工序和步骤的依据")?;
        let steps = update
            .steps
            .iter()
            .map(|step| required(step, "工序步骤").map(str::to_owned))
            .collect::<Result<Vec<_>>>()?;
        if steps.is_empty() {
            return Err(StoreError::Invalid("至少填写一道作业步骤".into()));
        }
        if update.materials.is_empty() && !update.no_new_material {
            return Err(StoreError::Invalid(
                "请分配工序用料，或裁定无新增投料".into(),
            ));
        }

        let ingest = self.ingest_record(id)?;
        let mut project = self.project(id)?;
        let mut page = self.page(id, page_id)?;
        let op_index = project
            .route
            .iter()
            .position(|op| op.id == page.operation_id)
            .ok_or_else(|| StoreError::NotFound(format!("工序 {}", page.operation_id)))?;
        let layout = self
            .library()?
            .layouts
            .into_iter()
            .find(|layout| layout.id == page.layout_id)
            .ok_or_else(|| StoreError::NotFound(format!("版式 {}", page.layout_id)))?;
        let table = &layout.map.materials;
        let capacity = table.rows as usize * table.groups.len();
        let other_pages = self.pages(id)?;
        let op_code = &project.route[op_index].code;
        check_kind_change(update.kind, op_code, &other_pages)?;
        let materials = build_materials(
            &ingest,
            &project,
            op_index,
            page_id,
            &other_pages,
            capacity,
            update.no_new_material,
            update.materials,
        )?;

        let mut parameters = update.parameters;
        let mut names = HashSet::new();
        for parameter in &mut parameters {
            parameter.name = required(&parameter.name, "参数名")?.to_owned();
            parameter.value = required(&parameter.value, "参数值")?.to_owned();
            if !names.insert(parameter.name.clone()) {
                return Err(StoreError::Invalid(format!(
                    "参数「{}」重复",
                    parameter.name
                )));
            }
            if parameter.sources.is_empty() {
                return Err(StoreError::Invalid(format!(
                    "参数「{}」缺少出处",
                    parameter.name
                )));
            }
            for source in &parameter.sources {
                check_source(source)?;
            }
        }

        let fields = [
            FieldRef::Header {
                field: HeaderField::Hsf,
            },
            FieldRef::Header {
                field: HeaderField::Esd,
            },
            FieldRef::Text {
                section: TextSection::Steps,
                index: None,
            },
        ];
        let previous = fields
            .each_ref()
            .map(|field| field_value(&page, field, &layout.map.formats));
        page.header.hsf = update.hsf;
        page.header.esd = update.esd;
        page.steps = steps;
        page.materials = materials;
        page.parameters = parameters;

        let op = &mut project.route[op_index];
        let target = FieldRef::Operation {
            operation_id: op.id.clone(),
        };
        let before = format!("{:?} / 无新增投料={}", op.kind, op.no_new_material);
        op.kind = update.kind;
        op.no_new_material = update.no_new_material;
        let after = format!("{:?} / 无新增投料={}", op.kind, op.no_new_material);
        let resolved = [
            format!("operation:{}:kind", op.code),
            format!("operation:{}:materials", op.code),
        ];
        let remaining: Vec<_> = match &op.state {
            WorkState::NeedsConfirmation { findings } | WorkState::Conflict { findings } => {
                findings
                    .iter()
                    .filter(|f| f.target == target && !resolved.contains(&f.id))
                    .cloned()
                    .collect()
            }
            _ => Vec::new(),
        };
        op.state = if remaining.is_empty() {
            WorkState::Draft
        } else {
            WorkState::NeedsConfirmation {
                findings: remaining,
            }
        };
        let revision = self.latest_revision(id)?.map_or(1, |r| r.number + 1);
        let basis = Source {
            kind: SourceKind::Engineer,
            reference: by.to_owned(),
            note: Some(basis.to_owned()),
        };
        page.overrides.push(FieldOverride {
            field: target,
            before,
            after,
            basis: basis.clone(),
            revision,
        });
        for (field, before) in fields.into_iter().zip(previous) {
            let after = field_value(&page, &field, &layout.map.formats).unwrap_or_default();
            let before = before.unwrap_or_default();
            // 防护勾选是裁定本身：即便与默认值相同也要留下工程师的记录。
            let decision = matches!(field, FieldRef::Header { .. });
            if decision || after != before {
                page.overrides.push(FieldOverride {
                    after,
                    before,
                    basis: basis.clone(),
                    field,
                    revision,
                });
            }
        }
        Ok((project, page))
    }
}

pub(crate) fn check_kind_change(
    kind: OperationKind,
    op_code: &str,
    other_pages: &[Page],
) -> Result<()> {
    if kind != OperationKind::Prefabrication
        && other_pages.iter().flat_map(|p| &p.materials).any(|m| {
            matches!(&m.role, MaterialRole::Restated { from_operation } if from_operation == op_code)
        })
    {
        return Err(StoreError::Invalid(
            "后序工序引用了本站预制件，须先处理引用才能改变本站类别".into(),
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_materials(
    ingest: &IngestRecord,
    project: &Project,
    op_index: usize,
    page_id: &str,
    other_pages: &[Page],
    capacity: usize,
    no_new_material: bool,
    inputs: Vec<RecipeMaterial>,
) -> Result<Vec<MaterialLine>> {
    if inputs.len() > capacity {
        return Err(StoreError::Invalid(format!(
            "本页版式最多可填写 {capacity} 行物料"
        )));
    }
    let mut materials = Vec::with_capacity(inputs.len());
    let mut seen = HashSet::new();
    for (i, input) in inputs.into_iter().enumerate() {
        let seq = i as u32 + 1;
        let line = match input {
            RecipeMaterial::Bom {
                bom_row,
                sheet,
                name,
                quantity,
                basis,
            } => {
                if no_new_material {
                    return Err(StoreError::Invalid(
                        "无新增投料工序不能再分配直接用料".into(),
                    ));
                }
                check_source(&basis)?;
                let bom = ingest.bom_line(sheet.as_deref(), bom_row).ok_or_else(|| {
                    StoreError::NotFound(match &sheet {
                        Some(sheet) => format!("BOM「{sheet}」第 {bom_row} 行"),
                        None => format!("生产 BOM 第 {bom_row} 行"),
                    })
                })?;
                let qty = amount(&quantity, &bom.unit)?;
                if let Some(whole) = bom.qty_product.as_ref().and_then(numeric) {
                    let qty = qty.ok_or_else(|| {
                        StoreError::Invalid(format!(
                            "物料 {} 的整机用量是数值，本工序也须填写数值",
                            bom.part_no
                        ))
                    })?;
                    let held: Vec<(&str, f64)> = other_pages
                        .iter()
                        .filter(|other| other.id != page_id)
                        .flat_map(|other| {
                            other
                                .materials
                                .iter()
                                .filter(|m| {
                                    m.part_no == bom.part_no
                                        && m.sources.first() == Some(&bom.source)
                                        && !matches!(m.role, MaterialRole::Restated { .. })
                                })
                                .filter_map(|line| numeric(&line.qty_page))
                                .map(|q| (other.operation_id.as_str(), q))
                        })
                        .collect();
                    let already: f64 = held.iter().map(|(_, q)| q).sum();
                    if already + qty - whole > f64::EPSILON * (already + qty).max(1.0) {
                        let held = if held.is_empty() {
                            "其他工序未分".to_owned()
                        } else {
                            let ops: Vec<String> =
                                held.iter().map(|(op, q)| format!("{op} {q}")).collect();
                            format!("已分给 {}", ops.join("、"))
                        };
                        return Err(StoreError::Invalid(format!(
                            "物料 {} 的累计分料超过 BOM 整机用量 {whole}：{held}，本页要分 {qty}。\
                             本工序装的是前道工序做好的组件时，用 restated 引用那道工序，不再分 BOM 用量",
                            bom.part_no
                        )));
                    }
                }
                // 缺省用 BOM 物料描述原文：只写名称时，同名的螺钉、盖板在页面上分不出规格。
                let name = match (name, &bom.specification) {
                    (Some(name), _) => required(&name, "物料名称")?.to_owned(),
                    (None, Some(spec)) => format!("{}\\{spec}", bom.name),
                    (None, None) => bom.name.clone(),
                };
                MaterialLine {
                    seq,
                    part_no: bom.part_no.clone(),
                    name,
                    role: MaterialRole::Direct,
                    qty_page: quantity,
                    qty_product: bom.qty_product.clone(),
                    occurrences: Vec::new(),
                    sources: vec![bom.source.clone(), basis],
                }
            }
            RecipeMaterial::Restated {
                operation_id,
                name,
                count,
                basis,
            } => {
                check_source(&basis)?;
                let prior = project.route[..op_index]
                    .iter()
                    .find(|op| op.id == operation_id)
                    .ok_or_else(|| StoreError::Invalid("预制件须引用路线中的前序工序".into()))?;
                let unclassified = prior.kind == OperationKind::Other
                    && ingest
                        .findings
                        .iter()
                        .any(|f| f.id == format!("operation:{}:kind", prior.code))
                    && !other_pages.iter().filter(|p| p.operation_id == prior.id).any(|p| {
                        p.overrides.iter().any(|o| {
                            matches!(&o.field, FieldRef::Operation { operation_id } if *operation_id == prior.id)
                        })
                    });
                if count == 0 || (prior.kind != OperationKind::Prefabrication && !unclassified) {
                    return Err(StoreError::Invalid(
                        "预制件数量须大于零，且须来自预制或待分类工序".into(),
                    ));
                }
                MaterialLine {
                    seq,
                    part_no: prior.code.clone(),
                    name: required(&name, "预制件名称")?.to_owned(),
                    role: MaterialRole::Restated {
                        from_operation: prior.code.clone(),
                    },
                    qty_page: Quantity::Count { value: count },
                    qty_product: None,
                    occurrences: Vec::new(),
                    sources: vec![basis],
                }
            }
        };
        if !seen.insert(line.part_no.clone()) {
            return Err(StoreError::Invalid(format!(
                "物料 {} 重复，请合并用量",
                line.part_no
            )));
        }
        materials.push(line);
    }
    Ok(materials)
}

fn required<'a>(value: &'a str, name: &str) -> Result<&'a str> {
    let value = value.trim();
    if value.is_empty() {
        return Err(StoreError::Invalid(format!("请填写{name}")));
    }
    Ok(value)
}

fn check_source(source: &Source) -> Result<()> {
    required(&source.reference, "证据出处").map(|_| ())
}

fn amount(quantity: &Quantity, unit: &str) -> Result<Option<f64>> {
    let value = match quantity {
        Quantity::Count { value } if *value > 0 && unit.eq_ignore_ascii_case("PC") => {
            f64::from(*value)
        }
        Quantity::Measured {
            value,
            unit: measure,
        } if *value > 0.0 && measure.eq_ignore_ascii_case(unit) => *value,
        Quantity::AsNeeded => return Ok(None),
        _ => {
            return Err(StoreError::Invalid(format!(
                "请填写与 BOM 单位 {unit} 一致的正数用量"
            )));
        }
    };
    Ok(Some(value))
}

fn numeric(quantity: &Quantity) -> Option<f64> {
    match quantity {
        Quantity::Count { value } => Some(f64::from(*value)),
        Quantity::Measured { value, .. } => Some(*value),
        Quantity::AsNeeded => None,
    }
}
