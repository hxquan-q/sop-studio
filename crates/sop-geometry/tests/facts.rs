//! 合成数据测试：一块四孔板、四颗螺钉和一根过盈销，外加变换链、装配树非法输入与排序。

use serde_json::{Value, json};
use sop_geometry::{
    AXIS_COINCIDENT_TOL, BodyCylinders, Convexity, Cylinder, Feature, Fit, FitBands, GeometryError,
    Instance, Provenance, Ray, Vec3, Xf3, coaxial_groups, features, fits, read_cylinders,
    read_instances, sort_features,
};

/// 列优先 4×4：平移在最后一列。
fn place(x: f64, y: f64, z: f64) -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [x, y, z, 1.0],
    ]
}

/// 绕 x 轴 90°（y → z，z → -y）再平移 (10, 0, 0)。
fn rotate_x_90_at_10() -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [10.0, 0.0, 0.0, 1.0],
    ]
}

const PLATE_HOLES: [(f64, f64); 4] = [(0.0, 0.0), (40.0, 0.0), (0.0, 30.0), (40.0, 30.0)];

/// `component.list` 里的一项完整放置，字段与 SolidCraft 的 `PlacementInfo` 一致。
struct Placement {
    id: u64,
    component: u64,
    parent: u64,
    name: String,
    transform: [[f64; 4]; 4],
}

fn placement_json(placement: &Placement) -> Value {
    json!({
        "id": placement.id,
        "component": placement.component,
        "parent": placement.parent,
        "name": placement.name,
        "transform": placement.transform,
        "grounded": false,
    })
}

/// 按真实形态组装实例清单：同一项放置既出现在父组件的 `children`, 也出现在
/// 被放置组件的 `occurrences` 里。展开只许走 `children`。
fn tree(components: &[(u64, &str, Option<u64>)], placements: &[Placement]) -> Value {
    let nodes: Vec<Value> = components
        .iter()
        .map(|&(id, name, parent)| {
            let occurrences: Vec<Value> = placements
                .iter()
                .filter(|p| p.component == id)
                .map(placement_json)
                .collect();
            let children: Vec<Value> = placements
                .iter()
                .filter(|p| p.parent == id)
                .map(placement_json)
                .collect();
            json!({
                "id": id,
                "name": name,
                "parent": parent,
                "bodies": [],
                "occurrences": occurrences,
                "children": children,
            })
        })
        .collect();
    json!({"components": nodes})
}

fn plate_placements() -> Vec<Placement> {
    let mut out = vec![Placement {
        id: 101,
        component: 2,
        parent: 0,
        name: "板:1".into(),
        transform: place(0.0, 0.0, 0.0),
    }];
    for (i, &(x, y)) in PLATE_HOLES.iter().enumerate() {
        out.push(Placement {
            id: 201 + i as u64,
            component: 3,
            parent: 0,
            name: format!("螺钉:{}", i + 1),
            transform: place(x, y, 0.0),
        });
    }
    out.push(Placement {
        id: 301,
        component: 4,
        parent: 0,
        name: "销:1".into(),
        transform: place(0.0, 0.0, 0.0),
    });
    out
}

fn plate_tree() -> Value {
    tree(
        &[
            (0, "总装", None),
            (2, "板", Some(0)),
            (3, "螺钉", Some(0)),
            (4, "销", Some(0)),
        ],
        &plate_placements(),
    )
}

fn plate_bodies() -> Result<BodyCylinders, GeometryError> {
    let cylinders: Vec<Value> = PLATE_HOLES
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            json!({
                "radius": 3.2,
                "origin": [x, y, 0.0],
                "axis": [0.0, 0.0, 1.0],
                "names": [format!("孔{}", i + 1)],
            })
        })
        .collect();
    let mut body = read_cylinders(
        json!({"body": "板", "cylinders": cylinders})
            .to_string()
            .as_bytes(),
    )?;
    for cylinder in &mut body.cylinders {
        cylinder.convexity = Convexity::Concave;
    }
    Ok(body)
}

/// 一根圆柱面。`body_topology` 在世界状态上计算，这里给的就是世界坐标。
fn one_cylinder(
    body: &str,
    radius: f64,
    origin: [f64; 3],
    axis: [f64; 3],
    convexity: Convexity,
) -> Result<BodyCylinders, GeometryError> {
    let mut parsed = read_cylinders(
        json!({
            "body": body,
            "cylinders": [
                {"radius": radius, "origin": origin, "axis": axis, "names": [body]}
            ]
        })
        .to_string()
        .as_bytes(),
    )?;
    for cylinder in &mut parsed.cylinders {
        cylinder.convexity = convexity;
    }
    Ok(parsed)
}

fn instance<'a>(instances: &'a [Instance], name: &str) -> Result<&'a Instance, GeometryError> {
    instances
        .iter()
        .find(|i| i.path.iter().any(|p| p.starts_with(name)))
        .ok_or_else(|| GeometryError::Invalid(format!("缺少实例 {name}")))
}

#[test]
fn plate_screws_and_pin() -> Result<(), GeometryError> {
    let instances = read_instances(plate_tree().to_string().as_bytes())?;
    let plate = instance(&instances, "板")?;
    let screws: Vec<&Instance> = instances
        .iter()
        .filter(|i| i.path.iter().any(|p| p.starts_with("螺钉")))
        .collect();
    let pin = instance(&instances, "销")?;
    assert_eq!(screws.len(), 4);

    let mut all = features(plate, &[plate_bodies()?], "sha256:aaa", "0.53.0")?;
    for (screw, &(x, y)) in screws.iter().zip(PLATE_HOLES.iter()) {
        let body = one_cylinder("螺钉", 3.0, [x, y, 0.0], [0.0, 0.0, 1.0], Convexity::Convex)?;
        all.extend(features(
            screw,
            std::slice::from_ref(&body),
            "sha256:aaa",
            "0.53.0",
        )?);
    }
    let pin_body = one_cylinder(
        "销",
        3.5,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        Convexity::Convex,
    )?;
    all.extend(features(
        pin,
        std::slice::from_ref(&pin_body),
        "sha256:aaa",
        "0.53.0",
    )?);
    sort_features(&mut all);
    assert_eq!(all.len(), 9);

    // 每根轴都落在板坐标系里的孔位。
    for feature in all.iter().filter(|f| f.role().is_some()) {
        let p = feature.axis.origin;
        let aligned = PLATE_HOLES
            .iter()
            .any(|&(x, y)| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9 && p.z.abs() < 1e-9);
        assert!(aligned, "轴原点 {:?} 不在孔位上", p);
        assert!((feature.axis.direction.z.abs() - 1.0).abs() < 1e-12);
    }

    let groups = coaxial_groups(&all);
    assert_eq!(groups.len(), 4);
    let records = fits(&all, &groups, FitBands::default())?;
    assert_eq!(records.len(), 5);
    let clearance = records.iter().filter(|r| r.fit == Fit::Clearance).count();
    let interference = records
        .iter()
        .filter(|r| r.fit == Fit::Interference)
        .count();
    assert_eq!(clearance, 4);
    assert_eq!(interference, 1);

    // 过盈那条：销直径更大，孔半径 3.2、销半径 3.5。
    let worst = records
        .iter()
        .find(|r| r.fit == Fit::Interference)
        .ok_or_else(|| GeometryError::Invalid("缺少过盈配合".into()))?;
    assert!((worst.gap + 0.3).abs() < 1e-9);
    assert_eq!(all[worst.hole].radius, 3.2);
    assert_eq!(all[worst.shaft].radius, 3.5);

    // 出处：摘要、引擎版本、实例路径、几何体和面名都随事实记录。
    let hole = &all[0];
    assert_eq!(hole.provenance.step_digest, "sha256:aaa");
    assert_eq!(hole.provenance.engine_version, "0.53.0");
    assert_eq!(hole.provenance.occurrence, "101");
    assert_eq!(hole.provenance.body, "板");
    assert_eq!(hole.provenance.faces, vec!["孔1".to_string()]);
    Ok(())
}

#[test]
fn instance_world_transform_composes_but_leaves_cylinders_alone() -> Result<(), GeometryError> {
    // 子装配整体绕 x 转 90° 再平移 (10,0,0)，其内的销在父级 (0,1,0)。
    // 子级平移取 y 而不是 x：x 是父级旋转轴，沿轴平移在子级先做还是后做结果相同，测不出组合顺序。
    let placements = vec![
        Placement {
            id: 11,
            component: 2,
            parent: 0,
            name: "子装配:1".into(),
            transform: rotate_x_90_at_10(),
        },
        Placement {
            id: 21,
            component: 3,
            parent: 2,
            name: "销:1".into(),
            transform: place(0.0, 1.0, 0.0),
        },
    ];
    let assembly = tree(
        &[
            (0, "总装", None),
            (2, "子装配", Some(0)),
            (3, "销", Some(2)),
        ],
        &placements,
    );
    let instances = read_instances(assembly.to_string().as_bytes())?;
    let pin = instance(&instances, "销")?;
    assert_eq!(pin.occurrence_id, "11/21");
    assert_eq!(pin.path, vec!["子装配:1".to_string(), "销:1".to_string()]);

    // 世界变换逐级累积：子级平移先应用，再套子装配的旋转与平移。
    // 子级 (0,1,0) 绕 x 转 90° 后为 (0,0,1)，再加 (10,0,0) 得 (10,0,1)。
    assert_eq!(
        pin.world.point(Vec3::new(0.0, 0.0, 0.0)),
        Vec3::new(10.0, 0.0, 1.0)
    );
    assert_eq!(
        pin.world.point(Vec3::new(0.0, 0.0, 1.0)),
        Vec3::new(10.0, -1.0, 1.0)
    );
    // 整向量核对：绕 x 转 90° 把 z 送到 -y，只查 z 分量会漏掉方向变化。
    assert_eq!(
        pin.world.direction(Vec3::new(0.0, 0.0, 1.0)),
        Vec3::new(0.0, -1.0, 0.0)
    );
    assert_eq!(
        pin.world.direction(Vec3::new(0.0, 1.0, 0.0)),
        Vec3::new(0.0, 0.0, 1.0)
    );

    // `body_topology` 已给出世界坐标，事实不再叠加实例变换，只借用实例记出处。
    let body = one_cylinder(
        "销",
        2.0,
        [10.0, 0.0, 1.0],
        [0.0, -1.0, 0.0],
        Convexity::Convex,
    )?;
    let facts = features(pin, &[body], "sha256:bbb", "0.53.0")?;
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].axis.origin, Vec3::new(10.0, 0.0, 1.0));
    assert_eq!(facts[0].axis.direction, Vec3::new(0.0, -1.0, 0.0));
    assert_eq!(facts[0].provenance.occurrence, "11/21");
    Ok(())
}

#[test]
fn coaxial_tolerance_boundaries() {
    let base = Ray {
        origin: Vec3::new(0.0, 0.0, 0.0),
        direction: Vec3::new(0.0, 0.0, 1.0),
    };
    let within = Ray {
        origin: Vec3::new(AXIS_COINCIDENT_TOL * 0.5, 0.0, 5.0),
        direction: Vec3::new(0.0, 0.0, -1.0),
    };
    let offset = Ray {
        origin: Vec3::new(AXIS_COINCIDENT_TOL * 100.0, 0.0, 0.0),
        direction: Vec3::new(0.0, 0.0, 1.0),
    };
    assert!(base.coincident(&within, 1e-6, AXIS_COINCIDENT_TOL));
    assert!(!base.coincident(&offset, 1e-6, AXIS_COINCIDENT_TOL));
}

#[test]
fn fit_bands_classify_gap() {
    let bands = FitBands::default();
    assert_eq!(bands.classify(0.0), Fit::Line);
    assert_eq!(bands.classify(0.0005), Fit::Line);
    assert_eq!(bands.classify(0.002), Fit::Clearance);
    assert_eq!(bands.classify(-0.002), Fit::Interference);
}

#[test]
fn ordering_is_independent_of_input_order() -> Result<(), GeometryError> {
    let instances = read_instances(plate_tree().to_string().as_bytes())?;
    let plate = instance(&instances, "板")?;
    let forward = features(plate, &[plate_bodies()?], "sha256:ccc", "0.53.0")?;

    let mut reversed = plate_bodies()?;
    reversed.cylinders.reverse();
    let backward = features(plate, &[reversed], "sha256:ccc", "0.53.0")?;

    assert_eq!(forward, backward);
    Ok(())
}

/// 同一实例、同一几何体、面名都为空时，排序仍须由轴线定序；否则结果取决于输入顺序。
#[test]
fn sort_breaks_ties_by_axis_when_face_lists_are_empty() {
    let at = |origin: Vec3, direction: Vec3| Feature {
        axis: Ray { origin, direction },
        radius: 1.0,
        extent: None,
        convexity: Convexity::Unknown,
        provenance: Provenance {
            step_digest: "sha256:ddd".into(),
            engine_version: "0.53.0".into(),
            occurrence: "101".into(),
            body: "件".into(),
            faces: Vec::new(),
        },
    };
    let along_z = at(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    let against_z = at(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0));
    let shifted = at(Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));

    let mut forward = vec![along_z.clone(), against_z.clone(), shifted.clone()];
    sort_features(&mut forward);
    let mut backward = vec![shifted, against_z, along_z];
    sort_features(&mut backward);

    assert_eq!(forward, backward);
    assert_eq!(
        forward[0].axis.origin, forward[1].axis.origin,
        "原点先于方向参与排序"
    );
    assert_eq!(forward[2].axis.origin, Vec3::new(5.0, 0.0, 0.0));
}

/// 同轴组引用的下标必须来自这批事实；越界说明组不是由它们算出的。
#[test]
fn group_indexing_missing_features_is_rejected() -> Result<(), GeometryError> {
    let instances = read_instances(plate_tree().to_string().as_bytes())?;
    let plate = instance(&instances, "板")?;
    let all = features(plate, &[plate_bodies()?], "sha256:ccc", "0.53.0")?;
    let mut groups = coaxial_groups(&all);
    groups[0].features.push(99);
    assert!(fits(&all, &groups, FitBands::default()).is_err());
    Ok(())
}

/// 轴向为零向量时无法确定轴线，不能悄悄沿用别的方向。
#[test]
fn zero_axis_feature_is_rejected() {
    let instance = Instance {
        occurrence_id: "1".into(),
        path: vec!["总装".into()],
        component_name: "件".into(),
        world: Xf3::IDENTITY,
        bodies: Vec::new(),
        first_placement: "1".into(),
    };
    let body = BodyCylinders {
        body: "件".into(),
        cylinders: vec![Cylinder {
            radius: 1.0,
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 0.0),
            names: Vec::new(),
            extent: None,
            convexity: Convexity::Unknown,
        }],
    };
    assert!(features(&instance, &[body], "sha256:aaa", "0.53.0").is_err());
}

/// 非单位轴向按长度归一后记为事实。
#[test]
fn non_unit_axis_is_normalized() -> Result<(), GeometryError> {
    let instance = Instance {
        occurrence_id: "1".into(),
        path: vec!["总装".into()],
        component_name: "件".into(),
        world: Xf3::IDENTITY,
        bodies: Vec::new(),
        first_placement: "1".into(),
    };
    let body = BodyCylinders {
        body: "件".into(),
        cylinders: vec![Cylinder {
            radius: 1.0,
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 5.0),
            names: Vec::new(),
            extent: None,
            convexity: Convexity::Unknown,
        }],
    };
    let facts = features(&instance, &[body], "sha256:aaa", "0.53.0")?;
    assert_eq!(facts[0].axis.direction, Vec3::new(0.0, 0.0, 1.0));
    Ok(())
}

#[test]
fn duplicate_component_id_is_rejected() {
    let tree = json!({
        "components": [
            {"id": 1, "name": "总装", "parent": null, "children": []},
            {"id": 1, "name": "重复", "parent": null, "children": []},
        ]
    });
    assert!(read_instances(tree.to_string().as_bytes()).is_err());
}

#[test]
fn cyclic_component_reference_is_rejected() {
    let placements = vec![
        Placement {
            id: 11,
            component: 2,
            parent: 0,
            name: "甲:1".into(),
            transform: place(0.0, 0.0, 0.0),
        },
        Placement {
            id: 21,
            component: 3,
            parent: 2,
            name: "乙:1".into(),
            transform: place(0.0, 0.0, 0.0),
        },
        Placement {
            id: 31,
            component: 2,
            parent: 3,
            name: "甲:2".into(),
            transform: place(0.0, 0.0, 0.0),
        },
    ];
    let assembly = tree(
        &[(0, "总装", None), (2, "甲", Some(0)), (3, "乙", Some(2))],
        &placements,
    );
    assert!(read_instances(assembly.to_string().as_bytes()).is_err());
}

#[test]
fn placement_without_transform_is_rejected() {
    let tree = json!({
        "components": [
            {"id": 0, "name": "总装", "parent": null, "children": [
                {"id": 11, "component": 2, "parent": 0, "name": "板:1"}
            ]},
            {"id": 2, "name": "板", "parent": 0, "children": []},
        ]
    });
    assert!(read_instances(tree.to_string().as_bytes()).is_err());
}

#[test]
fn results_array_is_accepted() -> Result<(), GeometryError> {
    let assembly = plate_tree();
    let results = json!([assembly]);
    let instances = read_instances(results.to_string().as_bytes())?;
    assert!(!instances.is_empty());
    Ok(())
}
