//! 按孔串归组。称谓只提供角色线索，轴段必须另有实测的凸圆柱和轴向交叠。

use super::*;
use sop_ingest::fastener::{Evidence, ProductEvidence, Role, product_evidence, role};
use sop_render::{FastenerShaft, ShaftAlignment};
use std::collections::BTreeMap;

struct Identity {
    property: Evidence,
    name: Option<Role>,
    bom: Option<(u32, Role)>,
    bom_conflict: bool,
}

impl Identity {
    fn roles(&self) -> impl Iterator<Item = Role> {
        [self.property.single(), self.name, self.bom.map(|(_, r)| r)]
            .into_iter()
            .flatten()
    }

    fn unique(&self) -> Option<Role> {
        let mut roles = self.roles();
        let first = roles.next()?;
        (!self.bom_conflict
            && !matches!(self.property, Evidence::Conflict { .. })
            && roles.all(|r| r == first))
        .then_some(first)
    }

    fn evidence(&self) -> Value {
        let mut evidence = json!({"role":self.unique()});
        match self.property {
            Evidence::One(role) => evidence["stepProperty"] = json!(role),
            Evidence::Conflict { .. } => evidence["stepPropertyConflict"] = json!(true),
            Evidence::Missing => (),
        }
        if let Some(role) = self.name {
            evidence["componentName"] = json!(role);
        }
        if let Some((row, role)) = self.bom {
            evidence["bom"] = json!({"row":row,"role":role});
            if self.bom_conflict {
                evidence["bom"]["roleConflict"] = json!(true);
            }
        }
        if self.unique().is_none() {
            evidence["conflict"] = json!(true);
        }
        evidence
    }
}

pub(super) struct Groups {
    identities: HashMap<String, Identity>,
    pub(super) products: HashMap<String, ProductEvidence>,
    shafts: Vec<FastenerShaft>,
}

pub(super) struct Members {
    pub includes_target: bool,
    pub candidates: Vec<Value>,
    pub contacts: Vec<(String, usize)>,
}

#[derive(Default)]
struct Candidate {
    segments: Vec<Value>,
    covered: HashSet<usize>,
    diameter_conflict: bool,
}

impl Candidate {
    fn add(
        &mut self,
        shaft: &FastenerShaft,
        axis: ShaftAlignment,
        layers: &[Layer],
        contacts: &mut Vec<(String, usize)>,
    ) {
        let mut overlaps = Vec::new();
        for (i, layer) in layers.iter().enumerate() {
            let overlap = layer.t[1].min(axis.t[1]) - layer.t[0].max(axis.t[0]);
            // 孔串端点取整到 1e-6 mm，端面相接不算穿入。
            if overlap <= 1e-6 {
                continue;
            }
            self.covered.insert(i);
            contacts.push((shaft.body.clone(), i));
            let conflict = axis.diameter_mm > layer.d_mm + 1e-6;
            self.diameter_conflict |= conflict;
            overlaps.push(json!({"layer":i,"lengthMm":overlap,"diameterConflict":conflict}));
        }
        if !overlaps.is_empty() {
            self.segments.push(json!({
                "body":shaft.body,"definitionFaces":shaft.definition_faces,
                "diameterMm":axis.diameter_mm,"offsetMm":axis.offset_mm,
                "t":axis.t,"overlaps":overlaps,
            }));
        }
    }
}

impl Groups {
    pub fn read(
        renderer: &mut Renderer,
        scene: &SceneBodies,
        step: &FsPath,
        record: Option<&IngestRecord>,
    ) -> Result<Self, RenderError> {
        let products = product_evidence(step)?;
        let mut bom = HashMap::new();
        let mut disputed_rods = HashSet::new();
        if let Some(record) = record {
            for line in &record.bom {
                let Some(kind) = specification::bom_role(line) else {
                    continue;
                };
                let conflict = specification::role_conflict(line, kind);
                for (candidate, contested) in ranked_candidates(record, line.row) {
                    if contested && kind.has_shaft() && cad_choice::reliable(candidate, false) {
                        disputed_rods.insert(candidate.occurrence_id.as_str());
                    }
                    if cad_choice::reliable(candidate, contested) {
                        bom.insert(
                            candidate.occurrence_id.as_str(),
                            ((line.row, kind), conflict),
                        );
                    }
                }
            }
        }
        let mut identities = HashMap::new();
        let mut rods = HashSet::new();
        for (path, name) in scene.components() {
            let identity = Identity {
                property: products.get(name).map_or(Evidence::Missing, |p| p.role),
                name: role(name),
                bom: bom.get(path).map(|b| b.0),
                bom_conflict: bom.get(path).is_some_and(|b| b.1),
            };
            if identity.property == Evidence::Missing && identity.roles().next().is_none() {
                if disputed_rods.contains(path) {
                    rods.insert(path.to_owned());
                }
                continue;
            }
            // 来源冲突不阻止核实轴段，但不能给它一个确定角色。
            if identity.property.shaft_hint() || identity.roles().any(Role::has_shaft) {
                rods.insert(path.to_owned());
            }
            identities.insert(path.to_owned(), identity);
        }
        let shafts = renderer.fastener_shafts(scene, &rods)?;
        Ok(Self {
            identities,
            shafts,
            products,
        })
    }

    pub(super) fn cylinders(&self, path: &str) -> impl Iterator<Item = &FastenerShaft> {
        self.shafts.iter().filter(move |s| s.occurrence == path)
    }

    pub(super) fn bom_row(&self, path: &str) -> Option<u32> {
        self.identities.get(path)?.bom.map(|(row, _)| row)
    }

    pub(super) fn role(&self, path: &str) -> Option<Role> {
        self.identities.get(path)?.unique()
    }

    pub(super) fn conflicted(&self, path: &str) -> bool {
        self.identities
            .get(path)
            .is_some_and(|id| id.unique().is_none())
    }

    pub fn identity(&self, occurrence: &str) -> Value {
        self.identities
            .get(occurrence)
            .map_or(Value::Null, Identity::evidence)
    }

    pub(super) fn profile(&self, stack: &Stack, body: &str) -> Vec<ShaftAlignment> {
        self.shafts
            .iter()
            .filter(|s| s.body == body)
            .filter_map(|s| s.align(stack.start, stack.axis))
            .collect()
    }

    // 同一可靠物料行的其他放置；不按相似孔径跨物料推断混装。
    pub(super) fn peer_profiles(&self, path: &str) -> BTreeMap<&str, Vec<ShaftAlignment>> {
        let mut peers = BTreeMap::new();
        let Some(key) = self.identities.get(path).and_then(|id| id.bom) else {
            return peers;
        };
        let mut by_path: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        for s in &self.shafts {
            let other = s.occurrence.as_str();
            if other != path
                && self
                    .identities
                    .get(other)
                    .is_some_and(|id| id.bom == Some(key) && id.unique() == Some(key.1))
            {
                by_path.entry(other).or_default().push(s);
            }
        }
        for (other, shafts) in by_path {
            if let [a, b] = shafts.as_slice()
                && a.body == b.body
            {
                peers.insert(other, shafts.iter().filter_map(|s| s.align_to(a)).collect());
            }
        }
        peers
    }

    pub fn match_stack(&self, stack: &Stack, targets: &HashSet<&String>) -> Members {
        let mut by_instance: BTreeMap<&str, Candidate> = BTreeMap::new();
        let mut includes_target = false;
        let mut contacts = Vec::new();
        for shaft in &self.shafts {
            // 组合件的垫圈和螺杆可以同属一个实例，只有孔层实体本身不能再作杆。
            if stack.layers.iter().any(|l| l.body == shaft.body) {
                continue;
            }
            let Some(axis) = shaft.align(stack.start, stack.axis) else {
                continue;
            };
            let candidate = by_instance.entry(&shaft.occurrence).or_default();
            let before = contacts.len();
            candidate.add(shaft, axis, &stack.layers, &mut contacts);
            includes_target |= contacts.len() > before && targets.contains(&shaft.body);
        }
        let candidates = by_instance.into_iter().filter(|(_, c)| !c.segments.is_empty()).map(|(path, c)| {
            json!({"occurrence":path,"identity":self.identity(path),"segments":c.segments,
                "overlapsEveryLayer":c.covered.len()==stack.layers.len(),"diameterConflict":c.diameter_conflict})
        }).collect();
        Members {
            includes_target,
            candidates,
            contacts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disagreeing_roles_keep_sources_but_do_not_select_a_shaft() {
        let id = Identity {
            property: Evidence::One(Role::Screw),
            name: None,
            bom: Some((9, Role::Nut)),
            bom_conflict: false,
        };
        assert_eq!(id.unique(), None);
        assert_eq!(
            id.evidence(),
            json!({"role":null,"stepProperty":"screw","bom":{"row":9,"role":"nut"},"conflict":true})
        );
    }
}
