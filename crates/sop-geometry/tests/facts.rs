//! 合成数据测试：一块四孔板、四颗螺钉和一根过盈销，外加变换链与容差边界。

use serde_json::{Value, json};
use sop_geometry::{
    AXIS_COINCIDENT_TOL, BodyCylinders, Convexity, Fit, FitBands, GeometryError, Instance, Ray,
    Vec3, coaxial_groups, features, fits, read_cylinders, read_instances, sort_features,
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

/// 绕 z 轴 90° 再平移 (10, 0, 0)。
fn rotate_z_90() -> [[f64; 4]; 4] {
    [
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [10.0, 0.0, 0.0, 1.0],
    ]
}

const PLATE_HOLES: [(f64, f64); 4] = [(0.0, 0.0), (40.0, 0.0), (0.0, 30.0), (40.0, 30.0)];

fn plate_tree() -> Value {
    let screws: Vec<Value> = PLATE_HOLES
        .iter()
        .enumerate()
        .map(|(i, &(x, y))| {
            json!({
                "id": 201 + i as u64,
                "component": 3,
                "name": format!("螺钉:{}", i + 1),
                "transform": place(x, y, 0.0),
            })
        })
        .collect();
    let mut children = vec![json!({
        "id": 101,
        "component": 2,
        "name": "板:1",
        "transform": place(0.0, 0.0, 0.0),
    })];
    children.extend(screws);
    children.push(json!({
        "id": 301,
        "component": 4,
        "name": "销:1",
        "transform": place(0.0, 0.0, 0.0),
    }));
    json!({
        "components": [
            {"id": 1, "name": "总装", "parent": null, "bodies": [], "children": children},
            {"id": 2, "name": "板", "parent": 1, "bodies": ["板"], "children": []},
            {"id": 3, "name": "螺钉", "parent": 1, "bodies": ["螺钉"], "children": []},
            {"id": 4, "name": "销", "parent": 1, "bodies": ["销"], "children": []},
        ]
    })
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

fn one_cylinder(
    body: &str,
    radius: f64,
    convexity: Convexity,
) -> Result<BodyCylinders, GeometryError> {
    let mut parsed = read_cylinders(
        json!({
            "body": body,
            "cylinders": [
                {"radius": radius, "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "names": [body]}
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

    let screw_body = one_cylinder("螺钉", 3.0, Convexity::Convex)?;
    let pin_body = one_cylinder("销", 3.5, Convexity::Convex)?;

    let mut all = features(plate, &[plate_bodies()?], "sha256:aaa", "0.53.0");
    for screw in screws {
        all.extend(features(
            screw,
            std::slice::from_ref(&screw_body),
            "sha256:aaa",
            "0.53.0",
        ));
    }
    all.extend(features(
        pin,
        std::slice::from_ref(&pin_body),
        "sha256:aaa",
        "0.53.0",
    ));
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
    let records = fits(&all, &groups, FitBands::default());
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
fn nested_placement_composes_transform() -> Result<(), GeometryError> {
    // 子装配整体绕 z 转 90° 再平移 (10,0,0)，其内的销在局部 (1,0,0) 沿 z 放置。
    let tree = json!({
        "components": [
            {"id": 1, "name": "总装", "parent": null, "children": [
                {"id": 11, "component": 2, "name": "子装配:1", "transform": rotate_z_90()}
            ]},
            {"id": 2, "name": "子装配", "parent": 1, "children": [
                {"id": 21, "component": 3, "name": "销:1", "transform": place(1.0, 0.0, 0.0)}
            ]},
            {"id": 3, "name": "销", "parent": 2, "children": []},
        ]
    });
    let instances = read_instances(tree.to_string().as_bytes())?;
    let pin = instance(&instances, "销")?;
    assert_eq!(pin.path, vec!["子装配:1".to_string(), "销:1".to_string()]);

    let position = pin.world.point(Vec3::new(0.0, 0.0, 0.0));
    assert!((position.x - 10.0).abs() < 1e-9);
    assert!((position.y - 1.0).abs() < 1e-9);
    let direction = pin.world.direction(Vec3::new(0.0, 0.0, 1.0));
    assert!((direction.z - 1.0).abs() < 1e-9);

    let body = one_cylinder("销", 2.0, Convexity::Convex)?;
    let facts = features(pin, &[body], "sha256:bbb", "0.53.0");
    assert_eq!(facts.len(), 1);
    assert!((facts[0].axis.origin.x - 10.0).abs() < 1e-9);
    assert!((facts[0].axis.origin.y - 1.0).abs() < 1e-9);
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
    let mut forward = features(plate, &[plate_bodies()?], "sha256:ccc", "0.53.0");

    let mut reversed = BodyCylinders {
        body: "板".to_string(),
        cylinders: plate_bodies()?.cylinders,
    };
    reversed.cylinders.reverse();
    let mut backward = features(plate, &[reversed], "sha256:ccc", "0.53.0");
    sort_features(&mut backward);

    let key = |f: &sop_geometry::Feature| {
        (
            f.provenance.faces.clone(),
            f.axis.origin.x.to_bits(),
            f.axis.origin.y.to_bits(),
        )
    };
    forward.sort_by_key(key);
    backward.sort_by_key(key);
    assert_eq!(forward, backward);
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
fn compact_child_without_placement_is_rejected() {
    let tree = json!({
        "components": [
            {"id": 1, "name": "总装", "parent": null, "occurrences": [{"id": 7, "component": 2}], "children": [7]},
            {"id": 2, "name": "零件", "parent": 1, "children": []},
        ]
    });
    assert!(read_instances(tree.to_string().as_bytes()).is_err());
}

#[test]
fn results_array_is_accepted() -> Result<(), GeometryError> {
    let tree = plate_tree();
    let results = json!([tree]);
    let instances = read_instances(results.to_string().as_bytes())?;
    assert!(!instances.is_empty());
    Ok(())
}
