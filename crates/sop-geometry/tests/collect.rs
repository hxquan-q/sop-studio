//! 采集编排：用假引擎核对调用顺序、分批、范围、出错位置和快照往返。

use std::collections::HashMap;
use std::fmt;

use serde_json::{Value, json};
use sop_geometry::{
    AxialCheck, CollectError, Collection, Convexity, Engine, Fit, Site, Step, Vec3, Version,
    collect,
};

#[derive(Debug, PartialEq)]
struct Refused(String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

struct Call {
    tool: bool,
    id: String,
    params: Value,
}

/// 面上点、面名、背离材料的法向。
type Normal = ([f64; 3], String, [f64; 3]);

/// 按几何体原名应答的假会话；`refuse` 让指定调用（命令或工具名，加几何体名或实例路径）失败。
#[derive(Default)]
struct Fake {
    tree: Value,
    cylinders: HashMap<String, Value>,
    faces: HashMap<String, Value>,
    normals: HashMap<String, Vec<Normal>>,
    refuse: Option<(String, String)>,
    calls: Vec<Call>,
}

impl Fake {
    fn refused(&self, id: &str, params: &Value) -> Result<(), Refused> {
        match &self.refuse {
            Some((which, key))
                if which == id && (params["body"] == key.as_str() || path_of(params) == *key) =>
            {
                Err(Refused(format!("{id} 被拒绝")))
            }
            _ => Ok(()),
        }
    }

    fn classify(&self, params: &Value) -> Result<Value, Refused> {
        let body = params["body"].as_str().unwrap_or_default();
        let table = self
            .normals
            .get(body)
            .ok_or_else(|| Refused(format!("没有几何体 {body}")))?;
        let points = params["points"]
            .as_array()
            .ok_or_else(|| Refused("缺少 points".into()))?;
        let results: Vec<Value> = points
            .iter()
            .map(|p| match table.iter().find(|(at, _, _)| json!(at) == *p) {
                Some((_, face, normal)) => {
                    json!({ "class": "on", "face": face, "normal": normal })
                }
                None => json!({ "class": "outside" }),
            })
            .collect();
        Ok(json!({ "body": body, "results": results }))
    }
}

impl Engine for Fake {
    type Error = Refused;

    fn command(&mut self, id: &str, params: Value) -> Result<Value, Refused> {
        self.calls.push(Call {
            tool: false,
            id: id.into(),
            params: params.clone(),
        });
        self.refused(id, &params)?;
        match id {
            "component.list" => Ok(self.tree.clone()),
            "inspect.classify_points" => self.classify(&params),
            "occurrence.properties" => Ok(json!({
                "occurrence": params["occurrence"],
                "path": params["path"],
                "total": {
                    "volume_mm3": 10.0,
                    "center_of_mass": [0.5, 0.5, 0.5],
                    "bbox": { "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0] }
                },
                "placement": {
                    "world": { "matrix": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] }
                }
            })),
            other => Err(Refused(format!("未知命令 {other}"))),
        }
    }

    fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, Refused> {
        self.calls.push(Call {
            tool: true,
            id: name.into(),
            params: arguments.clone(),
        });
        self.refused(name, &arguments)?;
        let body = arguments["body"].as_str().unwrap_or_default();
        let table = match (name, arguments["faces"].as_str()) {
            ("body_topology", Some("cylinders")) => &self.cylinders,
            ("body_topology", Some("all")) => &self.faces,
            _ => return Err(Refused(format!("未知工具调用 {name}"))),
        };
        table
            .get(body)
            .cloned()
            .ok_or_else(|| Refused(format!("没有几何体 {body}")))
    }
}

fn path_of(params: &Value) -> String {
    params["path"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join("/")
}

/// 一次调用的简写：工具或命令、名称，以及几何体与面级别或实例路径。
fn label(call: &Call) -> String {
    let kind = if call.tool { "tool" } else { "command" };
    let detail = match (call.params["body"].as_str(), call.params["faces"].as_str()) {
        (Some(body), Some(faces)) => format!("{body} {faces}"),
        (Some(body), None) => body.to_owned(),
        _ => path_of(&call.params),
    };
    format!("{kind} {} {detail}", call.id).trim_end().to_owned()
}

fn version() -> Version {
    Version {
        step_digest: "sha256:abc".into(),
        engine_version: "0.58.1".into(),
    }
}

/// 列优先 4×4：平移在最后一列。
fn place(x: f64, y: f64, z: f64) -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [x, y, z, 1.0],
    ]
}

/// 绕 z 转 90°（x → y，y → -x）再平移。
fn turn_z_at(x: f64, y: f64, z: f64) -> [[f64; 4]; 4] {
    [
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [x, y, z, 1.0],
    ]
}

/// `component.list` 的真实形态：放置同时出现在父组件的 `children` 与被放置组件的 `occurrences`。
/// 组件为 (编号, 名称, 几何体)，都放在根装配 0 下；放置为 (编号, 组件, 名称, 变换)。
fn tree(
    components: &[(u64, &str, &[&str])],
    placements: &[(u64, u64, &str, [[f64; 4]; 4])],
) -> Value {
    let full = |&(id, component, name, transform): &(u64, u64, &str, [[f64; 4]; 4])| {
        json!({
            "id": id,
            "component": component,
            "parent": 0,
            "name": name,
            "transform": transform,
            "grounded": false,
        })
    };
    let mut nodes = vec![json!({
        "id": 0,
        "name": "总装",
        "parent": null,
        "bodies": [],
        "occurrences": [],
        "children": placements.iter().map(full).collect::<Vec<_>>(),
    })];
    for &(id, name, bodies) in components {
        nodes.push(json!({
            "id": id,
            "name": name,
            "parent": 0,
            "bodies": bodies,
            "occurrences": placements.iter().filter(|p| p.1 == id).map(full).collect::<Vec<_>>(),
            "children": [],
        }));
    }
    json!({ "active": 0, "active_path": [], "components": nodes, "pending_moves": [] })
}

/// 一块两孔板和两颗同款螺钉。螺钉的首个放置 201 绕 z 转 90° 放在 x=10，第二颗 202 只平移到 x=40。
/// 螺钉体在自己坐标系里的杆轴过 (1,0,0)，因此 201 的杆在 (10,1,0)，202 的杆在 (41,0,0)；
/// 板上两孔就开在这两处。SolidCraft 按原名给出的是首个放置 201 的世界坐标。
fn plate_and_screws() -> Fake {
    let mut fake = Fake {
        tree: tree(
            &[(2, "板", &["板体"]), (3, "螺钉", &["螺钉体"])],
            &[
                (101, 2, "板:1", place(0.0, 0.0, 0.0)),
                (201, 3, "螺钉:1", turn_z_at(10.0, 0.0, 0.0)),
                (202, 3, "螺钉:2", place(40.0, 0.0, 0.0)),
            ],
        ),
        ..Fake::default()
    };
    fake.cylinders.insert(
        "板体".into(),
        json!({ "body": "板体", "cylinders": [
            { "radius": 3.2, "origin": [10.0, 1.0, 0.0], "axis": [0.0, 0.0, 1.0], "names": ["孔A"], "extent": [0.0, 10.0] },
            { "radius": 3.2, "origin": [41.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "names": ["孔B"], "extent": [0.0, 10.0] },
        ]}),
    );
    fake.faces.insert(
        "板体".into(),
        json!({ "body": "板体", "edges": [], "faces": [
            { "name": "顶面", "point": [0.0, 0.0, 10.0], "surface_type": "plane" },
            { "name": "孔A", "point": [10.0, 4.2, 5.0], "surface_type": "cylinder" },
            { "name": "孔B", "point": [44.2, 0.0, 5.0], "surface_type": "cylinder" },
        ]}),
    );
    fake.normals.insert(
        "板体".into(),
        vec![
            ([10.0, 4.2, 5.0], "孔A".into(), [0.0, -1.0, 0.0]),
            ([44.2, 0.0, 5.0], "孔B".into(), [-1.0, 0.0, 0.0]),
        ],
    );
    fake.cylinders.insert(
        "螺钉体".into(),
        json!({ "body": "螺钉体", "cylinders": [
            { "radius": 3.0, "origin": [10.0, 1.0, 0.0], "axis": [0.0, 0.0, 1.0], "names": ["杆"], "extent": [0.0, 20.0] },
        ]}),
    );
    fake.faces.insert(
        "螺钉体".into(),
        json!({ "body": "螺钉体", "edges": [], "faces": [
            { "name": "杆", "point": [10.0, 4.0, 5.0], "surface_type": "cylinder" },
        ]}),
    );
    fake.normals.insert(
        "螺钉体".into(),
        vec![([10.0, 4.0, 5.0], "杆".into(), [0.0, 1.0, 0.0])],
    );
    fake
}

#[test]
fn steps_run_in_order_and_a_repeated_part_is_measured_once()
-> Result<(), Box<dyn std::error::Error>> {
    let mut fake = plate_and_screws();
    let collection = collect(&mut fake, &version(), &[])?;

    assert_eq!(
        fake.calls.iter().map(label).collect::<Vec<_>>(),
        vec![
            "command component.list",
            "tool body_topology 板体 cylinders",
            "tool body_topology 板体 all",
            "command inspect.classify_points 板体",
            "tool body_topology 螺钉体 cylinders",
            "tool body_topology 螺钉体 all",
            "command inspect.classify_points 螺钉体",
            "command occurrence.properties 101",
            "command occurrence.properties 201",
            "command occurrence.properties 202",
        ]
    );
    // 每根合并圆柱一个点，`face` 不传。
    let classify = fake
        .calls
        .iter()
        .find(|c| c.id == "inspect.classify_points")
        .ok_or("缺少分类调用")?;
    assert_eq!(
        classify.params,
        json!({ "body": "板体", "points": [[10.0, 4.2, 5.0], [44.2, 0.0, 5.0]] })
    );

    // 第二颗螺钉的杆按两份放置的世界变换从 (10,1,0) 搬到 (41,0,0)，要先撤掉 201 的转向。
    let shafts: Vec<(&str, Vec3)> = collection
        .features
        .iter()
        .filter(|f| f.convexity == Convexity::Convex)
        .map(|f| (f.provenance.occurrence.as_str(), f.axis.origin))
        .collect();
    assert_eq!(
        shafts,
        vec![
            ("201", Vec3::new(10.0, 1.0, 0.0)),
            ("202", Vec3::new(41.0, 0.0, 0.0))
        ]
    );
    assert!(
        collection
            .features
            .iter()
            .filter(|f| f.provenance.occurrence == "101")
            .all(|f| f.convexity == Convexity::Concave)
    );
    assert_eq!(collection.groups.len(), 2);
    assert_eq!(collection.fits.len(), 2);
    assert!(
        collection
            .fits
            .iter()
            .all(|r| r.fit == Fit::Clearance && r.axial == AxialCheck::Overlapping)
    );
    assert_eq!(
        collection
            .snapshot
            .instances
            .iter()
            .map(|i| i.path.as_str())
            .collect::<Vec<_>>(),
        vec!["101", "201", "202"]
    );
    assert_eq!(collection.snapshot.version, version());
    Ok(())
}

#[test]
fn classify_points_are_sent_in_batches_of_256() -> Result<(), Box<dyn std::error::Error>> {
    let mut fake = Fake {
        tree: tree(
            &[(2, "多孔板", &["多孔板体"])],
            &[(101, 2, "多孔板:1", place(0.0, 0.0, 0.0))],
        ),
        ..Fake::default()
    };
    let count = 300;
    let x = |i: usize| i as f64 * 10.0;
    let cylinders: Vec<Value> = (0..count)
        .map(|i| json!({ "radius": 1.0, "origin": [x(i), 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "names": [format!("孔{i}")] }))
        .collect();
    let faces: Vec<Value> = (0..count)
        .map(|i| json!({ "name": format!("孔{i}"), "point": [x(i) + 1.0, 0.0, 0.5], "surface_type": "cylinder" }))
        .collect();
    fake.cylinders.insert(
        "多孔板体".into(),
        json!({ "body": "多孔板体", "cylinders": cylinders }),
    );
    fake.faces.insert(
        "多孔板体".into(),
        json!({ "body": "多孔板体", "edges": [], "faces": faces }),
    );
    fake.normals.insert(
        "多孔板体".into(),
        (0..count)
            .map(|i| ([x(i) + 1.0, 0.0, 0.5], format!("孔{i}"), [-1.0, 0.0, 0.0]))
            .collect(),
    );

    let collection = collect(&mut fake, &version(), &[])?;
    let batches: Vec<&Value> = fake
        .calls
        .iter()
        .filter(|c| c.id == "inspect.classify_points")
        .map(|c| &c.params["points"])
        .collect();
    assert_eq!(
        batches
            .iter()
            .map(|p| p.as_array().map_or(0, Vec::len))
            .collect::<Vec<_>>(),
        vec![256, 44]
    );
    // 第二批从第 257 根圆柱接着发，顺序不乱。
    assert_eq!(batches[1][0], json!([x(256) + 1.0, 0.0, 0.5]));
    assert_eq!(collection.features.len(), count);
    assert!(
        collection
            .features
            .iter()
            .all(|f| f.convexity == Convexity::Concave)
    );
    Ok(())
}

#[test]
fn a_failed_call_stops_and_names_the_step_instance_and_body()
-> Result<(), Box<dyn std::error::Error>> {
    let mut fake = plate_and_screws();
    fake.refuse = Some(("inspect.classify_points".into(), "螺钉体".into()));
    match collect(&mut fake, &version(), &[]) {
        Err(CollectError::Engine { site, source }) => {
            assert_eq!(
                site,
                Site {
                    step: Step::Classify,
                    occurrence: Some("201".into()),
                    body: Some("螺钉体".into()),
                }
            );
            assert_eq!(source, Refused("inspect.classify_points 被拒绝".into()));
        }
        Err(other) => return Err(format!("错误种类不对：{other}").into()),
        Ok(_) => return Err("应当失败".into()),
    }
    // 失败后不再继续调用。
    assert_eq!(
        fake.calls.last().map(label).as_deref(),
        Some("command inspect.classify_points 螺钉体")
    );

    let mut fake = plate_and_screws();
    fake.refuse = Some(("occurrence.properties".into(), "202".into()));
    let error = collect(&mut fake, &version(), &[])
        .err()
        .ok_or("应当失败")?;
    assert_eq!(
        error.site(),
        &Site {
            step: Step::Properties,
            occurrence: Some("202".into()),
            body: None,
        }
    );
    Ok(())
}

#[test]
fn scope_limits_calls_to_bodies_of_the_selected_instances() -> Result<(), Box<dyn std::error::Error>>
{
    // 只采第二颗螺钉：螺钉体按原名取（落在首个放置 201 上），板体不碰。
    let mut fake = plate_and_screws();
    let collection = collect(&mut fake, &version(), &["202"])?;
    assert_eq!(
        fake.calls.iter().map(label).collect::<Vec<_>>(),
        vec![
            "command component.list",
            "tool body_topology 螺钉体 cylinders",
            "tool body_topology 螺钉体 all",
            "command inspect.classify_points 螺钉体",
            "command occurrence.properties 202",
        ]
    );
    assert_eq!(collection.scope, vec!["202".to_string()]);
    assert_eq!(collection.features.len(), 1);
    assert_eq!(collection.features[0].provenance.occurrence, "202");
    assert_eq!(
        collection.features[0].axis.origin,
        Vec3::new(41.0, 0.0, 0.0)
    );
    assert!(collection.fits.is_empty());
    assert_eq!(collection.snapshot.instances.len(), 1);

    let mut fake = plate_and_screws();
    let error = collect(&mut fake, &version(), &["999"])
        .err()
        .ok_or("不存在的范围应当报错")?;
    assert_eq!(error.site().step, Step::Scope);
    assert_eq!(fake.calls.len(), 1);
    Ok(())
}

#[test]
fn collection_round_trips_through_json() -> Result<(), Box<dyn std::error::Error>> {
    let mut fake = plate_and_screws();
    let collection = collect(&mut fake, &version(), &[])?;
    let text = serde_json::to_string(&collection)?;
    let back: Collection = serde_json::from_str(&text)?;
    assert_eq!(back, collection);
    Ok(())
}
