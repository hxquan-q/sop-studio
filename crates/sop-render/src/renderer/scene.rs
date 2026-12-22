//! 把装配树的定义实体与 SolidCraft 世界场景的实际放置一一核对。

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Deserialize;
use serde_json::{Value, json};
use sop_geometry::{
    AXIS_PARALLEL_TOL, CollectError, Convexity, Cylinder, CylinderQuery, Engine, Instance, Ray,
    Vec3,
};

use super::{Renderer, STEP_TIMEOUT};
use crate::RenderError;
use crate::camera::Bounds;
use crate::session::Link;

type WorldBodyBounds = BTreeMap<String, ([f64; 3], [f64; 3])>;

/// 直管内外圆柱面的轴线间距和两端位置的容差。
const TUBE_TOL_MM: f64 = 0.01;

fn valid_bounds(bounds: &Bounds) -> bool {
    (0..3).all(|i| {
        let (min, max) = (bounds.min[i], bounds.max[i]);
        min.is_finite() && max.is_finite() && min <= max
    })
}

fn measured_bounds(value: &Value, within: Bounds) -> Result<WorldBodyBounds, RenderError> {
    for field in ["warnings", "unmeasured_bodies"] {
        if value
            .get(field)
            .is_some_and(|v| v.as_array().is_none_or(|items| !items.is_empty()))
        {
            return Err(RenderError::Protocol(format!(
                "inspect.measure 未完整测量场景实体：{field}"
            )));
        }
    }
    let bodies = value["bodies"]
        .as_array()
        .ok_or_else(|| RenderError::Protocol("inspect.measure 缺少实体列表".into()))?;
    if value["body_count"].as_u64() != Some(bodies.len() as u64) {
        return Err(RenderError::Protocol("inspect.measure 实体数量不符".into()));
    }
    let mut result = BTreeMap::new();
    for body in bodies {
        let name = body["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| RenderError::Protocol("inspect.measure 缺少场景实体名".into()))?;
        if body["closed"] != true {
            return Err(RenderError::Protocol(format!(
                "无法确认场景实体 {name} 闭合"
            )));
        }
        let bounds = Bounds::from_json(&body["bbox"])
            .filter(valid_bounds)
            .ok_or_else(|| RenderError::Protocol(format!("场景实体 {name} 的包围盒无效")))?;
        if (0..3).any(|i| bounds.max[i] < within.min[i] || bounds.min[i] > within.max[i]) {
            return Err(RenderError::Protocol(format!(
                "场景实体 {name} 的包围盒与查询范围不相交"
            )));
        }
        if result
            .insert(name.to_owned(), (bounds.min, bounds.max))
            .is_some()
        {
            return Err(RenderError::Protocol(format!("场景实体名重复：{name}")));
        }
    }
    Ok(result)
}

#[derive(Deserialize)]
struct World {
    bodies: Vec<Body>,
}

#[derive(Deserialize)]
struct Body {
    name: String,
    definition: String,
}

/// 一次检查的索引。正查包括子树，反查只返回实体直属的完整实例路径。
#[derive(Default)]
pub struct SceneBodies {
    instances: Vec<Instance>,
    subtrees: HashMap<String, Vec<String>>,
    owners: HashMap<String, String>,
}

/// 候选实例直属实体上的一段外凸圆柱，坐标与场景实体名均属于实际放置。
#[derive(Debug, Clone)]
pub struct FastenerShaft {
    pub occurrence: String,
    pub body: String,
    /// 首个放置的定义面名，不是其他实例的面索引。
    pub definition_faces: Vec<String>,
    segment: CylinderSegment,
}

/// 实例直属实体上的圆柱段，凸凹需按实际截面验证。
#[derive(Debug, Clone)]
pub struct PartCylinder {
    pub occurrence: String,
    pub body: String,
    segment: CylinderSegment,
}

/// 直管：圆柱面同轴且只有两种半径，小的贯穿大的全长。坐标为世界系。
/// 引擎会把断开的同轴圆柱面并成一段，两端细、中间粗的实心件也符合，须另查管内有无材料。
#[derive(Debug, Clone, PartialEq)]
pub struct Tube {
    pub occurrence: String,
    /// 外圆柱面两端的轴心。
    pub ends: [[f64; 3]; 2],
    pub bore_radius: f64,
    pub outer_radius: f64,
}

#[derive(Debug, Clone)]
struct CylinderSegment {
    axis: Ray,
    extent: (f64, f64),
    diameter_mm: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShaftAlignment {
    pub diameter_mm: f64,
    /// 轴段两端到孔串轴线的最大垂距。
    pub offset_mm: f64,
    /// 沿孔串方向、相对起点的投影区间，单位 mm。
    pub t: [f64; 2],
}

impl FastenerShaft {
    pub fn align_to(&self, reference: &Self) -> Option<ShaftAlignment> {
        let Ray {
            origin: p,
            direction: d,
        } = reference.segment.axis;
        self.align([p.x, p.y, p.z], [d.x, d.y, d.z])
    }

    pub fn align(&self, start: [f64; 3], axis: [f64; 3]) -> Option<ShaftAlignment> {
        self.segment.align(start, axis)
    }
}

impl PartCylinder {
    pub fn align(&self, start: [f64; 3], axis: [f64; 3]) -> Option<ShaftAlignment> {
        self.segment.align(start, axis)
    }
}

impl CylinderSegment {
    fn from_cylinder(cylinder: &Cylinder) -> Option<Self> {
        Some(Self {
            axis: Ray {
                origin: cylinder.origin,
                direction: cylinder.axis,
            },
            extent: cylinder.extent?,
            diameter_mm: cylinder.radius * 2.0,
        })
    }

    fn align(&self, start: [f64; 3], axis: [f64; 3]) -> Option<ShaftAlignment> {
        let hole = Ray {
            origin: Vec3::new(start[0], start[1], start[2]),
            direction: Vec3::new(axis[0], axis[1], axis[2]).unit()?,
        };
        if !self.axis.parallel(&hole, AXIS_PARALLEL_TOL) {
            return None;
        }
        let ends = [self.extent.0, self.extent.1].map(|s| self.axis.at(s) - hole.origin);
        let [a, b] = ends.map(|p| p.dot(hole.direction));
        let [d1, d2] = ends.map(|p| p.cross(hole.direction).norm());
        let offset_mm = d1.max(d2);
        (offset_mm <= 0.1).then_some(ShaftAlignment {
            diameter_mm: self.diameter_mm,
            offset_mm,
            t: [a.min(b), a.max(b)],
        })
    }
}

fn tube(occurrence: &str, parts: &[&CylinderSegment]) -> Option<Tube> {
    let by_diameter =
        |a: &&&CylinderSegment, b: &&&CylinderSegment| a.diameter_mm.total_cmp(&b.diameter_mm);
    let small = parts.iter().min_by(by_diameter)?.diameter_mm;
    let large = parts.iter().max_by(by_diameter)?;
    let (axis, large) = (large.axis, large.diameter_mm);
    let same = |a: f64, b: f64| (a - b).abs() <= 0.002;
    let (mut bores, mut outer) = (Vec::new(), [f64::INFINITY, f64::NEG_INFINITY]);
    for part in parts {
        if !axis.coincident(&part.axis, AXIS_PARALLEL_TOL, TUBE_TOL_MM) {
            return None;
        }
        let [a, b] = [part.extent.0, part.extent.1]
            .map(|t| (part.axis.at(t) - axis.origin).dot(axis.direction));
        if same(part.diameter_mm, large) {
            outer = [outer[0].min(a.min(b)), outer[1].max(a.max(b))];
        } else if same(part.diameter_mm, small) {
            bores.push([a.min(b), a.max(b)]);
        } else {
            return None;
        }
    }
    let through = |b: &[f64; 2]| b[0] <= outer[0] + TUBE_TOL_MM && b[1] >= outer[1] - TUBE_TOL_MM;
    bores.iter().any(through).then(|| Tube {
        occurrence: occurrence.to_owned(),
        ends: outer.map(|t| axis.at(t)).map(|p| [p.x, p.y, p.z]),
        bore_radius: small / 2.,
        outer_radius: large / 2.,
    })
}

struct GeometryLink<'a>(&'a mut dyn Link);

impl Engine for GeometryLink<'_> {
    type Error = RenderError;

    fn command(&mut self, id: &str, params: Value) -> Result<Value, RenderError> {
        self.0.command(id, params, STEP_TIMEOUT)
    }

    fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, RenderError> {
        self.0.tool(name, arguments, STEP_TIMEOUT)
    }
}

impl Renderer {
    pub fn scene_bodies(&mut self) -> Result<SceneBodies, RenderError> {
        let components =
            self.session
                .command("component.list", json!({"compact":false}), STEP_TIMEOUT)?;
        let world =
            self.session
                .command("inspect.measure", json!({"names_only":true}), STEP_TIMEOUT)?;
        SceneBodies::from_scene(components, world)
    }

    /// 查找与指定世界包围盒相交的场景实体，返回各实体完整的世界包围盒。
    pub fn bodies_within(
        &mut self,
        min: [f64; 3],
        max: [f64; 3],
    ) -> Result<WorldBodyBounds, RenderError> {
        let within = Bounds { min, max };
        if !valid_bounds(&within) {
            return Err(RenderError::Invalid("查询范围的包围盒无效".into()));
        }
        let value = self.session.command(
            "inspect.measure",
            json!({"within":{"min":min,"max":max},"mode":"intersects"}),
            STEP_TIMEOUT,
        )?;
        measured_bounds(&value, within)
    }

    pub fn fastener_shafts(
        &mut self,
        scene: &SceneBodies,
        occurrences: &HashSet<String>,
    ) -> Result<Vec<FastenerShaft>, RenderError> {
        let mut link = GeometryLink(self.session.as_mut());
        let query = CylinderQuery::new(&mut link, &scene.instances);
        scene.cylinders(occurrences, query, |occurrence, body, cylinder| {
            if cylinder.convexity != Convexity::Convex {
                return None;
            }
            Some(FastenerShaft {
                segment: CylinderSegment::from_cylinder(&cylinder)?,
                occurrence: occurrence.to_owned(),
                body: body.to_owned(),
                definition_faces: cylinder.names,
            })
        })
    }

    /// 所给实例中的直管，每个实例最多一段。
    pub fn tubes(
        &mut self,
        scene: &SceneBodies,
        occurrences: &HashSet<String>,
    ) -> Result<Vec<Tube>, RenderError> {
        let cylinders = self.part_cylinders(scene, occurrences)?;
        let mut parts = BTreeMap::<&str, Vec<&CylinderSegment>>::new();
        for part in &cylinders {
            parts
                .entry(&part.occurrence)
                .or_default()
                .push(&part.segment);
        }
        let single = |path: &str| scene.direct_bodies(path).count() == 1;
        Ok(parts
            .iter()
            .filter(|(path, _)| single(path))
            .filter_map(|(path, parts)| tube(path, parts))
            .collect())
    }

    pub fn part_cylinders(
        &mut self,
        scene: &SceneBodies,
        occurrences: &HashSet<String>,
    ) -> Result<Vec<PartCylinder>, RenderError> {
        let mut link = GeometryLink(self.session.as_mut());
        let query = CylinderQuery::unclassified(&mut link, &scene.instances);
        scene.cylinders(occurrences, query, |occurrence, body, cylinder| {
            Some(PartCylinder {
                segment: CylinderSegment::from_cylinder(&cylinder)?,
                occurrence: occurrence.to_owned(),
                body: body.to_owned(),
            })
        })
    }
}

impl SceneBodies {
    fn cylinders<T>(
        &self,
        occurrences: &HashSet<String>,
        mut query: CylinderQuery<'_, GeometryLink<'_>>,
        make: impl Fn(&str, &str, Cylinder) -> Option<T>,
    ) -> Result<Vec<T>, RenderError> {
        let mut selected: Vec<_> = occurrences.iter().collect();
        selected.sort_unstable();
        let mut result = Vec::new();
        for occurrence in selected {
            let bodies = query.at(occurrence).map_err(|e| match e {
                CollectError::Engine { source, .. } => source,
                CollectError::Output { .. } => RenderError::Protocol(e.to_string()),
            })?;
            // 场景索引和圆柱查询都按该实例的定义实体顺序展开。
            for (body, measured) in self.direct_bodies(occurrence).zip(bodies) {
                for cylinder in measured.cylinders {
                    if let Some(item) = make(occurrence, body, cylinder) {
                        result.push(item);
                    }
                }
            }
        }
        Ok(result)
    }

    fn from_scene(components: Value, world: Value) -> Result<Self, RenderError> {
        let instances = sop_geometry::instances_from(components)
            .map_err(|e| RenderError::Invalid(e.to_string()))?;
        let world: World =
            serde_json::from_value(world).map_err(|e| RenderError::Protocol(e.to_string()))?;
        let mut measured = HashMap::new();
        let mut definitions = HashSet::new();
        for body in &world.bodies {
            if measured
                .insert(body.name.as_str(), body.definition.as_str())
                .is_some()
            {
                return Err(RenderError::Invalid(format!(
                    "场景实体名重复：{}",
                    body.name
                )));
            }
            definitions.insert(body.definition.as_str());
        }

        // v0.63.0 WorldNames：保留标识影响整机；同名路径只在同一组件内有歧义。
        let reserved = definitions.iter().any(|name| name.contains("@occ["))
            || instances.iter().any(|i| {
                i.path
                    .iter()
                    .any(|name| name.contains('/') || name.contains("@occ["))
            });
        let mut labels = HashMap::new();
        for instance in &instances {
            for source in &instance.bodies {
                *labels.entry((source, &instance.path)).or_insert(0usize) += 1;
            }
        }

        let mut index = Self::default();
        for instance in &instances {
            let path = instance.occurrence_id.as_str();
            for source in &instance.bodies {
                let first = instance.first_placement.as_deref().ok_or_else(|| {
                    RenderError::Invalid(format!("无法确定实例 {path} 的实体 {source} 的首个放置"))
                })?;
                let name = if path == first {
                    source.clone()
                } else {
                    let candidate = format!("{source} ({})", instance.path.join("/"));
                    if reserved
                        || labels[&(source, &instance.path)] > 1
                        || definitions.contains(candidate.as_str())
                    {
                        let encoded = serde_json::to_string(source)
                            .map_err(|e| RenderError::Protocol(e.to_string()))?;
                        let mut key = format!("{encoded}@occ[{path}]");
                        while definitions.contains(key.as_str()) {
                            key.push('#');
                        }
                        key
                    } else {
                        candidate
                    }
                };
                if measured.get(name.as_str()).copied() != Some(source.as_str()) {
                    return Err(RenderError::Invalid(format!(
                        "实例 {path} 缺少与定义 {source} 匹配的场景实体 {name}"
                    )));
                }
                if let Some(other) = index.owners.insert(name.clone(), path.to_owned()) {
                    return Err(RenderError::Invalid(format!(
                        "场景实体 {name} 的实例路径有歧义：{other}、{path}"
                    )));
                }
                let mut ancestor = Some(path);
                while let Some(id) = ancestor {
                    index
                        .subtrees
                        .entry(id.to_owned())
                        .or_default()
                        .push(name.clone());
                    ancestor = id.rsplit_once('/').map(|(parent, _)| parent);
                }
            }
        }
        for body in &world.bodies {
            if index.owners.contains_key(&body.definition) && !index.owners.contains_key(&body.name)
            {
                return Err(RenderError::Invalid(format!(
                    "定义 {} 有无法定位的场景实体 {}",
                    body.definition, body.name
                )));
            }
        }
        index.instances = instances;
        Ok(index)
    }

    /// 完整实例路径和组件定义名，不使用放置的显示名称。
    pub fn components(&self) -> impl Iterator<Item = (&str, &str)> {
        self.instances
            .iter()
            .map(|i| (i.occurrence_id.as_str(), i.component_name.as_str()))
    }

    pub fn direct_bodies(&self, occurrence: &str) -> impl Iterator<Item = &str> {
        self.subtrees
            .get(occurrence)
            .into_iter()
            .flatten()
            .filter(move |name| self.owners[*name] == occurrence)
            .map(String::as_str)
    }

    pub fn bodies(&self, occurrence: &str) -> Result<&[String], RenderError> {
        self.subtrees
            .get(occurrence)
            .map(Vec::as_slice)
            .ok_or_else(|| {
                RenderError::Invalid(format!("实例 {occurrence} 不存在或没有可检查的实体"))
            })
    }

    pub fn occurrence(&self, body: &str) -> Result<&str, RenderError> {
        self.owners
            .get(body)
            .map(String::as_str)
            .ok_or_else(|| RenderError::Invalid(format!("场景实体 {body} 没有对应的完整实例路径")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(second: &str) -> Value {
        let identity = json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
        json!({"components":[
            {"id":0,"name":"Root","children":[
                {"id":1,"component":7,"name":"A","transform":identity},
                {"id":10,"component":7,"name":second,"transform":identity}
            ]},
            {"id":7,"name":"Plate","bodies":["Plate"],
             "occurrences":[{"id":1,"parent":0},{"id":10,"parent":0}]}
        ]})
    }

    #[test]
    fn repeated_or_reserved_labels_use_escaped_ids() -> Result<(), RenderError> {
        for label in ["A", "B/C", "B@occ["] {
            let scene = SceneBodies::from_scene(
                pair(label),
                json!({"bodies":[
                    {"name":"\"Plate\"@occ[10]","definition":"Plate"},
                    {"name":"Plate","definition":"Plate"}
                ]}),
            )?;
            assert_eq!(scene.bodies("1")?, ["Plate"]);
            assert_eq!(scene.occurrence("\"Plate\"@occ[10]")?, "10");
        }
        let mut tree = pair("B");
        tree["components"][0]["bodies"] = json!(["\"Plate\"@occ[10]"]);
        let scene = SceneBodies::from_scene(
            tree,
            json!({"bodies":[
                {"name":"Plate","definition":"Plate"},
                {"name":"\"Plate\"@occ[10]","definition":"\"Plate\"@occ[10]"},
                {"name":"\"Plate\"@occ[10]#","definition":"Plate"}
            ]}),
        )?;
        assert_eq!(scene.occurrence("\"Plate\"@occ[10]#")?, "10");
        assert!(scene.occurrence("\"Plate\"@occ[10]").is_err());
        Ok(())
    }

    struct Topology(std::vec::IntoIter<Value>);

    impl Link for Topology {
        fn tool(
            &mut self,
            name: &str,
            args: Value,
            _: std::time::Duration,
        ) -> Result<Value, RenderError> {
            match name {
                "body_topology" => assert_eq!(args["body"], "Plate"),
                "call_command" if args["id"] == "occurrence.properties" => {
                    assert_eq!(args["params"]["path"], json!([1]))
                }
                "call_command" if args["id"] == "view.pick" => {
                    assert_eq!(args["params"]["all"], true);
                    assert_eq!(args["params"]["rays"][0]["dir"], json!([-0.6, -0.8, 0.]));
                }
                "call_command" => {
                    assert_eq!(args["id"], "inspect.classify_points");
                    assert_eq!(args["params"]["body"], "Plate");
                }
                _ => return Err(RenderError::Invalid(name.into())),
            }
            self.0.next().ok_or(RenderError::Broken)
        }

        fn is_broken(&self) -> bool {
            false
        }

        fn mark_broken(&mut self) {}
    }

    fn renderer(replies: Vec<Value>) -> Renderer {
        Renderer {
            session: Box::new(Topology(replies.into_iter())),
            version: String::new(),
            work_dir: Default::default(),
            shots: 0,
        }
    }

    #[test]
    fn oblique_end_uses_axis_hit_not_the_box_corner() -> Result<(), RenderError> {
        let axis = [0.6, 0.8, 0.];
        let rod = crate::BoreLayer {
            start: [0.; 3],
            axis,
            t: [0., 9.8],
            diameter_mm: 4.,
        };
        let mut points = vec![json!({"class":"on","face":"seat","normal":axis}); 4];
        points.push(json!({"class":"on","face":"end","normal":axis}));
        let mut r = renderer(vec![
            json!({"body":"Plate","faces":[
                {"surface_type":"plane","exact":true,"point":[0,0,0],"plane_normal":axis,"index":1,"name":"seat"},
                {"surface_type":"plane","exact":true,"point":[6,8,0],"plane_normal":axis,"index":2,"name":"end"}]}),
            json!({"coordinate_frame":"world","occurrence":1,"path":[1],"body_count":1,"bodies":[{"name":"Plate","path":[1],"bbox":{"min":[-4,-4,-4],"max":[7.6,9.2,4]}}]}),
            json!({"hits":[[{"occurrence":[1],"body":"Plate","point":[6,8,0]}]]}),
            json!({"body":"Plate","results":points}),
        ]);
        let ends = r
            .fastener_ends("1", "Plate", &rod, 7., 1.)?
            .ok_or(RenderError::Broken)?;
        assert_eq!(ends.tip_t - ends.seat_t, 10.);
        assert!(!ends.outer_verified);
        Ok(())
    }

    fn topology() -> Vec<Value> {
        vec![
            json!({"body":"Plate","cylinders":[
                {"radius":2,"origin":[3,0,0],"axis":[0,0,1],"names":["shaft"],"extent":[2,12]},
                {"radius":1,"origin":[3,0,0],"axis":[0,0,1],"names":["bore"],"extent":[2,12]},
                {"radius":4,"origin":[3,0,0],"axis":[0,0,1],"names":["head"]}
            ]}),
            json!({"body":"Plate","faces":[
                {"name":"shaft","surface_type":"cylinder","point":[5,0,7]},
                {"name":"bore","surface_type":"cylinder","point":[4,0,7]},
                {"name":"head","surface_type":"cylinder","point":[7,0,1]}
            ]}),
            json!({"body":"Plate","results":[
                {"class":"on","face":"shaft","normal":[1,0,0]},
                {"class":"on","face":"bore","normal":[-1,0,0]},
                {"class":"on","face":"head","normal":[1,0,0]}
            ]}),
        ]
    }

    #[test]
    fn shafts_reuse_the_definition_but_follow_the_direct_world_body() -> Result<(), RenderError> {
        let mut tree = pair("B");
        let children = &mut tree["components"][0]["children"];
        children[0]["transform"][3][0] = json!(3);
        children[1]["transform"] =
            json!([[0, 0, -1, 0], [0, 1, 0, 0], [1, 0, 0, 0], [12, 0, 0, 1]]);
        tree["components"][1]["children"] = json!([{
            "id":2,"component":8,"name":"C","transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]
        }]);
        tree["components"] = json!([
            tree["components"][0], tree["components"][1],
            {"id":8,"name":"Child","bodies":["Washer"],"occurrences":[{"id":2,"parent":7}]}
        ]);
        let scene = SceneBodies::from_scene(
            tree,
            json!({"bodies":[
                {"name":"Plate","definition":"Plate"}, {"name":"Plate (B)","definition":"Plate"},
                {"name":"Washer","definition":"Washer"}, {"name":"Washer (B/C)","definition":"Washer"}
            ]}),
        )?;
        assert_eq!(
            scene.components().collect::<Vec<_>>(),
            [
                ("1", "Plate"),
                ("1/2", "Child"),
                ("10", "Plate"),
                ("10/2", "Child")
            ]
        );
        assert_eq!(scene.bodies("10")?, ["Plate (B)", "Washer (B/C)"]);
        let selected = HashSet::from(["1".into(), "10".into()]);
        let mut renderer = renderer(topology());
        let shafts = renderer.fastener_shafts(&scene, &selected)?;
        assert_eq!(shafts.len(), 2);
        assert_eq!(shafts[0].body, "Plate");
        assert_eq!(shafts[1].body, "Plate (B)");
        assert_eq!(shafts[1].occurrence, "10");
        assert_eq!(
            shafts[1].align([20.0, 0.0, 0.0], [-2.0, 0.0, 0.0]),
            Some(ShaftAlignment {
                diameter_mm: 4.0,
                offset_mm: 0.0,
                t: [-4.0, 6.0]
            })
        );
        assert!(shafts[0].align([3.0, 0.1, 0.0], [0.0, 0.0, 1.0]).is_some());
        assert!(
            shafts[0]
                .align([3.0, 0.101, 0.0], [0.0, 0.0, 1.0])
                .is_none()
        );
        assert!(
            shafts[0]
                .align([3.0, 0.0, 0.0], [0.002, 0.0, 1.0])
                .is_none()
        );
        assert!(
            shafts[0]
                .align([3.0, 0.09, 0.0], [0.0, 0.001, 1.0])
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn wrong_body_and_cancelled_classification_are_not_empty_matches() -> Result<(), RenderError> {
        let scene = SceneBodies::from_scene(
            pair("B"),
            json!({"bodies":[
                {"name":"Plate","definition":"Plate"}, {"name":"Plate (B)","definition":"Plate"}
            ]}),
        )?;
        let selected = HashSet::from(["10".into()]);
        for i in 0..3 {
            let mut replies = topology();
            replies[i]["body"] = json!("Other");
            assert!(matches!(
                renderer(replies).fastener_shafts(&scene, &selected),
                Err(RenderError::Protocol(_))
            ));
        }
        let mut replies = topology();
        replies.pop();
        assert!(matches!(
            renderer(replies).fastener_shafts(&scene, &selected),
            Err(RenderError::Broken)
        ));
        Ok(())
    }

    #[test]
    fn incomplete_or_ambiguous_world_never_falls_back_to_first_placement() {
        let first = json!({"name":"Plate","definition":"Plate"});
        let copy = json!({"name":"Plate (B)","definition":"Plate"});
        for bodies in [
            json!([first]),
            json!([first, copy, copy]),
            json!([first,{"name":"Plate (B)","definition":"Other"}]),
        ] {
            assert!(SceneBodies::from_scene(pair("B"), json!({"bodies":bodies})).is_err());
        }
        let mut tree = pair("B");
        tree["components"][1]["occurrences"] = json!([]);
        assert!(SceneBodies::from_scene(tree, json!({"bodies":[first,copy]})).is_err());
    }

    fn identity() -> Value {
        json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]])
    }

    fn tilted() -> Value {
        json!([
            [0.8, -0.6, 0, 0],
            [0, 0, -1, 0],
            [0.6, 0.8, 0, 0],
            [10, 20, 30, 1]
        ])
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9)
    }

    fn detect(transform: Value, cylinders: Value) -> Result<Vec<Tube>, RenderError> {
        let mut tree = pair("B");
        tree["components"][0]["children"][1]["transform"] = transform;
        let scene = SceneBodies::from_scene(
            tree,
            json!({"bodies":[
                {"name":"Plate","definition":"Plate"},
                {"name":"Plate (B)","definition":"Plate"}
            ]}),
        )?;
        let selected = HashSet::from(["10".to_owned()]);
        renderer(vec![json!({"body":"Plate","cylinders":cylinders})]).tubes(&scene, &selected)
    }

    #[test]
    fn oblique_tube_follows_its_placement() -> Result<(), RenderError> {
        let tubes = detect(
            tilted(),
            json!([
                {"radius":3,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]},
                {"radius":2,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]}
            ]),
        )?;
        assert_eq!(tubes.len(), 1);
        let tube = tubes.first().ok_or(RenderError::Broken)?;
        assert_eq!(tube.occurrence, "10");
        assert!((tube.bore_radius - 2.).abs() < 1e-9);
        assert!((tube.outer_radius - 3.).abs() < 1e-9);
        assert!(near(tube.ends[0], [10., 20., 30.]), "{:?}", tube.ends);
        assert!(near(tube.ends[1], [16., 28., 30.]), "{:?}", tube.ends);
        Ok(())
    }

    #[test]
    fn reversed_cylinder_axes_are_still_one_tube() -> Result<(), RenderError> {
        let tubes = detect(
            identity(),
            json!([
                {"radius":3,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]},
                {"radius":2,"origin":[0,0,10],"axis":[0,0,-1],"extent":[0,10]}
            ]),
        )?;
        assert_eq!(tubes.len(), 1);
        let tube = tubes.first().ok_or(RenderError::Broken)?;
        assert!(near(tube.ends[0], [0., 0., 0.]), "{:?}", tube.ends);
        assert!(near(tube.ends[1], [0., 0., 10.]), "{:?}", tube.ends);
        assert!((tube.bore_radius - 2.).abs() < 1e-9);
        assert!((tube.outer_radius - 3.).abs() < 1e-9);
        Ok(())
    }

    #[test]
    fn non_tubes_are_not_returned() -> Result<(), RenderError> {
        let cases = [
            (
                "stepped",
                json!([
                    {"radius":3,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]},
                    {"radius":2,"origin":[0,0,0],"axis":[0,0,1],"extent":[10,15]}
                ]),
            ),
            (
                "offset",
                json!([
                    {"radius":3,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]},
                    {"radius":2,"origin":[0.02,0,0],"axis":[0,0,1],"extent":[0,10]}
                ]),
            ),
            (
                "three radii",
                json!([
                    {"radius":3,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]},
                    {"radius":2,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]},
                    {"radius":1,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]}
                ]),
            ),
            (
                "blind",
                json!([
                    {"radius":3,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,10]},
                    {"radius":2,"origin":[0,0,0],"axis":[0,0,1],"extent":[0,4]}
                ]),
            ),
        ];
        for (name, cylinders) in cases {
            assert!(detect(identity(), cylinders)?.is_empty(), "{name}");
        }
        Ok(())
    }
}
