use std::collections::BTreeSet;

use super::{AuditError, Element, Result, Workbook, alternate, flatten, shape_text};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flow {
    pub nodes: Vec<FlowNode>,
    pub connectors: Vec<FlowConnector>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowNode {
    pub id: String,
    pub name: String,
    pub text: String,
    pub preset: Option<String>,
}

/// 起止端按 DrawingML 原文记录，不代表工艺方向。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowConnector {
    pub id: String,
    pub start: Option<String>,
    pub end: Option<String>,
    pub head: Option<String>,
    pub tail: Option<String>,
}

impl Workbook {
    /// 读取工作表绘图中可见的自选图形和连接线。
    pub fn flow(&self, name: &str) -> Result<Flow> {
        let entry = self
            .sheets
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| AuditError::MissingSheet(name.to_owned()))?;
        let sheet = Element::parse(self.require(&entry.path)?)?;
        if sheet.name != "worksheet" {
            return Ok(Flow::default());
        }
        let mut children = Vec::new();
        flatten(&sheet, &mut children);
        let Some(link) = children.into_iter().find(|el| el.name == "drawing") else {
            return Ok(Flow::default());
        };
        let rid = link
            .attr("id")
            .ok_or_else(|| AuditError::Xml(format!("{name} 的绘图缺少关系 ID")))?;
        let rels = self.rels(&entry.path)?;
        let mut matches = rels.iter().filter(|r| r.id == rid);
        let rel = matches
            .next()
            .ok_or_else(|| AuditError::MissingPart(format!("{name} 的内部绘图关系 {rid}")))?;
        if matches.next().is_some() {
            return Err(AuditError::Xml(format!("{name} 的绘图关系 ID {rid} 重复")));
        }
        if !rel.kind.ends_with("/drawing") {
            return Err(AuditError::Xml(format!("{name} 的绘图关系类型错误")));
        }
        let drawing = Element::parse(self.require(&rel.target)?)?;
        if drawing.name != "wsDr" {
            return Err(AuditError::Xml(format!("{name} 的绘图格式不符")));
        }
        let mut flow = Flow::default();
        {
            let mut anchors = Vec::new();
            flatten(&drawing, &mut anchors);
            let mut ids = BTreeSet::new();
            for anchor in anchors {
                if matches!(
                    anchor.name.as_str(),
                    "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor"
                ) {
                    flow.read_objects(anchor, &mut ids)?;
                }
            }
        }
        Ok(flow)
    }
}

impl Flow {
    fn read_objects<'a>(
        &mut self,
        container: &'a Element,
        ids: &mut BTreeSet<&'a str>,
    ) -> Result<()> {
        for el in container.children() {
            let nv = match el.name.as_str() {
                "AlternateContent" => {
                    if let Some(branch) = alternate(el) {
                        self.read_objects(branch, ids)?;
                    }
                    continue;
                }
                "grpSp" => el.child("nvGrpSpPr"),
                "sp" => el.child("nvSpPr"),
                "cxnSp" => el.child("nvCxnSpPr"),
                _ => continue,
            };
            let props = nv.and_then(|n| n.child("cNvPr"));
            if matches!(props.and_then(|p| p.attr("hidden")), Some("1" | "true")) {
                continue;
            }
            if el.name == "grpSp" {
                self.read_objects(el, ids)?;
                continue;
            }
            let id = props
                .and_then(|p| p.attr("id"))
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| AuditError::Xml("绘图对象缺少 ID".into()))?;
            if !ids.insert(id) {
                return Err(AuditError::Xml(format!("绘图对象 ID {id} 重复")));
            }
            if el.name == "sp" {
                self.nodes.push(FlowNode {
                    id: id.to_owned(),
                    name: props
                        .and_then(|p| p.attr("name"))
                        .unwrap_or_default()
                        .to_owned(),
                    text: el.child("txBody").map(shape_text).unwrap_or_default(),
                    preset: el
                        .path(&["spPr", "prstGeom"])
                        .and_then(|g| g.attr("prst"))
                        .map(str::to_owned),
                });
            } else {
                let connection = nv.and_then(|n| n.child("cNvCxnSpPr"));
                let line = el.path(&["spPr", "ln"]);
                let endpoint = |tag: &str| {
                    connection
                        .and_then(|c| c.child(tag))?
                        .attr("id")
                        .map(str::to_owned)
                };
                let arrow = |tag: &str| {
                    line.and_then(|l| l.child(tag))?
                        .attr("type")
                        .map(str::to_owned)
                };
                self.connectors.push(FlowConnector {
                    id: id.to_owned(),
                    start: endpoint("stCxn"),
                    end: endpoint("endCxn"),
                    head: arrow("headEnd"),
                    tail: arrow("tailEnd"),
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbook::SheetEntry;

    fn book(drawing: &str) -> Workbook {
        Workbook {
            parts: [
                ("xl/worksheets/s.xml".into(), br#"<worksheet><drawing r:id="d"/></worksheet>"#.to_vec()),
                ("xl/worksheets/_rels/s.xml.rels".into(), br#"<Relationships><Relationship Id="d" Type="test/drawing" Target="../drawings/d.xml"/></Relationships>"#.to_vec()),
                ("xl/drawings/d.xml".into(), drawing.as_bytes().to_vec()),
            ].into(),
            sheets: vec![SheetEntry {
                name: "流程".into(),
                hidden: false,
                path: "xl/worksheets/s.xml".into(),
                print_area: None,
                print_area_declared: false,
            }],
            shared: Vec::new(),
            styles: Vec::new(),
        }
    }

    #[test]
    fn broken_drawing_is_not_an_empty_flow() {
        let mut workbook = book("<wsDr/>");
        workbook.parts.remove("xl/worksheets/_rels/s.xml.rels");
        assert!(workbook.flow("流程").is_err());
        assert!(workbook.table("流程").is_ok());
    }

    #[test]
    fn visible_group_members_and_raw_connector_ends() -> Result<()> {
        let flow = book(r#"<xdr:wsDr><mc:AlternateContent><mc:Choice><xdr:twoCellAnchor>
            <xdr:grpSp><xdr:grpSp>
                <sp><nvSpPr><cNvPr id="2" name="工序"/></nvSpPr>
                    <txBody><a:p><a:r><a:t>装配</a:t></a:r></a:p></txBody></sp>
                <sp><nvSpPr><cNvPr id="3"/></nvSpPr><spPr><a:prstGeom prst="diamond"/></spPr></sp>
                <sp><nvSpPr><cNvPr id="4" hidden="1"/></nvSpPr></sp>
                <mc:AlternateContent><mc:Fallback><cxnSp>
                    <nvCxnSpPr><cNvPr id="5"/><cNvCxnSpPr><a:stCxn id="2" idx="1"/></cNvCxnSpPr></nvCxnSpPr>
                    <spPr><a:ln><a:headEnd type="triangle"/><a:tailEnd type="none"/></a:ln></spPr>
                </cxnSp></mc:Fallback></mc:AlternateContent>
            </xdr:grpSp>
            <grpSp><nvGrpSpPr><cNvPr id="6" hidden="true"/></nvGrpSpPr>
                <cxnSp><nvCxnSpPr><cNvPr id="7"/></nvCxnSpPr></cxnSp></grpSp>
            </xdr:grpSp></xdr:twoCellAnchor></mc:Choice>
            <mc:Fallback><oneCellAnchor><sp><nvSpPr><cNvPr id="2"/></nvSpPr></sp></oneCellAnchor></mc:Fallback>
            </mc:AlternateContent></xdr:wsDr>"#).flow("流程")?;
        assert_eq!(flow.nodes.len(), 2);
        assert_eq!(flow.nodes[0].id, "2");
        assert_eq!(flow.nodes[0].name, "工序");
        assert_eq!(flow.nodes[0].text, "装配");
        assert_eq!(flow.nodes[1].text, "");
        assert_eq!(flow.nodes[1].preset.as_deref(), Some("diamond"));
        assert_eq!(
            flow.connectors,
            [FlowConnector {
                id: "5".into(),
                start: Some("2".into()),
                end: None,
                head: Some("triangle".into()),
                tail: Some("none".into()),
            }]
        );
        Ok(())
    }

    #[test]
    fn refuses_ambiguous_object_ids() {
        for second in [r#"id="2""#, ""] {
            let xml = format!(
                r#"<wsDr>
                <oneCellAnchor><sp><nvSpPr><cNvPr id="2"/></nvSpPr></sp></oneCellAnchor>
                <absoluteAnchor><sp><nvSpPr><cNvPr {second}/></nvSpPr></sp></absoluteAnchor>
            </wsDr>"#
            );
            assert!(matches!(book(&xml).flow("流程"), Err(AuditError::Xml(_))));
        }
    }
}
