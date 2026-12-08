//! 面级输出与分类结果的解析，以及由二者判定圆柱凸凹。

use serde_json::json;
use sop_geometry::{
    Classification, Classified, Convexity, FacePoint, Vec3, convexities, cylinder_convexity,
    read_classification, read_cylinders, read_face_points,
};

fn topology() -> serde_json::Value {
    json!({
        "body": "板",
        "faces": [
            {
                "index": 0,
                "name": "孔1",
                "point": [3.2, 0.0, 1.0],
                "surface_type": "cylinder",
                "cylinder": {"radius": 3.2, "origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0]},
            },
            {
                "index": 1,
                "name": "顶面",
                "point": [0.0, 0.0, 5.0],
                "plane_normal": [0.0, 0.0, 1.0],
                "surface_type": "plane",
            },
            {
                "index": 2,
                "name": "轴1",
                "point": [13.2, 0.0, 1.0],
                "surface_type": "cylinder",
                "cylinder": {"radius": 3.0, "origin": [10.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0]},
            },
        ],
    })
}

fn merged() -> serde_json::Value {
    json!({
        "body": "板",
        "cylinders": [
            {
                "radius": 3.2,
                "origin": [0.0, 0.0, 0.0],
                "axis": [0.0, 0.0, 1.0],
                "names": ["孔1"],
                "extent": [0.0, 4.0],
            },
            {
                "radius": 3.0,
                "origin": [10.0, 0.0, 0.0],
                "axis": [0.0, 0.0, 1.0],
                "names": ["轴1"],
            },
        ],
    })
}

fn classification(normals: &[(&str, [f64; 3])]) -> serde_json::Value {
    let results: Vec<serde_json::Value> = normals
        .iter()
        .map(|(face, normal)| json!({"class": "on", "face": face, "normal": normal}))
        .collect();
    json!([{"body": "板", "results": results}])
}

#[test]
fn face_points_skip_planar_faces_and_keep_names() -> Result<(), sop_geometry::GeometryError> {
    let faces = read_face_points(topology().to_string().as_bytes())?;
    assert_eq!(faces.body, "板");
    assert_eq!(faces.points.len(), 2);
    assert_eq!(faces.points[0].face, "孔1");
    assert_eq!(faces.points[0].point, Vec3::new(3.2, 0.0, 1.0));
    assert_eq!(faces.points[1].face, "轴1");
    Ok(())
}

#[test]
fn merged_extent_is_parsed() -> Result<(), sop_geometry::GeometryError> {
    let body = read_cylinders(merged().to_string().as_bytes())?;
    assert_eq!(body.cylinders[0].extent, Some((0.0, 4.0)));
    assert_eq!(body.cylinders[0].convexity, Convexity::Unknown);
    assert_eq!(body.cylinders[1].extent, None);
    Ok(())
}

#[test]
fn normals_decide_hole_and_shaft() -> Result<(), sop_geometry::GeometryError> {
    let cylinders = read_cylinders(merged().to_string().as_bytes())?.cylinders;
    let faces = read_face_points(topology().to_string().as_bytes())?;
    // 法向背离材料：孔的面法向指向轴线（-x），外圆柱面法向向外（+x）。
    let classification = read_classification(
        classification(&[("孔1", [-1.0, 0.0, 0.0]), ("轴1", [1.0, 0.0, 0.0])])
            .to_string()
            .as_bytes(),
    )?;
    let found = convexities(&cylinders, &faces, &classification)?;
    assert_eq!(found, vec![Convexity::Concave, Convexity::Convex]);
    Ok(())
}

#[test]
fn missing_or_non_boundary_samples_stay_unknown() -> Result<(), sop_geometry::GeometryError> {
    let cylinders = read_cylinders(merged().to_string().as_bytes())?.cylinders;
    let faces = read_face_points(topology().to_string().as_bytes())?;
    let outside = Classification {
        body: "板".into(),
        results: vec![Classified::Outside, Classified::Outside],
    };
    assert_eq!(
        convexities(&cylinders, &faces, &outside)?,
        vec![Convexity::Unknown, Convexity::Unknown]
    );

    // 面名对不上的结果不采纳。
    let wrong_face = Classification {
        body: "板".into(),
        results: vec![
            Classified::On {
                face: "别的面".into(),
                normal: Vec3::new(-1.0, 0.0, 0.0),
            },
            Classified::Inside,
        ],
    };
    assert_eq!(
        convexities(&cylinders, &faces, &wrong_face)?,
        vec![Convexity::Unknown, Convexity::Unknown]
    );
    Ok(())
}

#[test]
fn conflicting_samples_make_the_cylinder_unknown() -> Result<(), sop_geometry::GeometryError> {
    let cylinders = read_cylinders(merged().to_string().as_bytes())?.cylinders;
    let cylinder = &cylinders[0];
    let samples = vec![
        (
            FacePoint {
                face: "孔1".into(),
                point: Vec3::new(3.2, 0.0, 1.0),
            },
            Classified::On {
                face: "孔1".into(),
                normal: Vec3::new(-1.0, 0.0, 0.0),
            },
        ),
        (
            FacePoint {
                face: "孔1".into(),
                point: Vec3::new(-3.2, 0.0, 1.0),
            },
            Classified::On {
                face: "孔1".into(),
                normal: Vec3::new(-1.0, 0.0, 0.0),
            },
        ),
    ];
    assert_eq!(cylinder_convexity(cylinder, &samples), Convexity::Unknown);
    Ok(())
}

#[test]
fn unnormalized_normals_keep_their_direction() -> Result<(), sop_geometry::GeometryError> {
    // 解析阶段已把法向归一，走 `read_classification` 到不了 `cylinder_convexity` 的归一化分支；
    // 这里直接构造未归一的 `Classified`，验证它按两侧归一后比较，法向长度不影响判定。
    let cylinders = read_cylinders(merged().to_string().as_bytes())?.cylinders;
    let hole = vec![(
        FacePoint {
            face: "孔1".into(),
            point: Vec3::new(3.2, 0.0, 1.0),
        },
        Classified::On {
            face: "孔1".into(),
            normal: Vec3::new(-10.0, 0.0, 0.0),
        },
    )];
    assert_eq!(cylinder_convexity(&cylinders[0], &hole), Convexity::Concave);

    let shaft = vec![(
        FacePoint {
            face: "轴1".into(),
            point: Vec3::new(13.2, 0.0, 1.0),
        },
        Classified::On {
            face: "轴1".into(),
            normal: Vec3::new(3.0, 0.0, 0.0),
        },
    )];
    assert_eq!(cylinder_convexity(&cylinders[1], &shaft), Convexity::Convex);

    // 法向为零向量时没有任何方向信息，解析阶段就判为非法输入。
    let zero = classification(&[("孔1", [0.0, 0.0, 0.0]), ("轴1", [1.0, 0.0, 0.0])]);
    assert!(read_classification(zero.to_string().as_bytes()).is_err());
    Ok(())
}

#[test]
fn point_on_axis_has_no_radial_direction() -> Result<(), sop_geometry::GeometryError> {
    let cylinders = read_cylinders(merged().to_string().as_bytes())?.cylinders;
    let on_axis = vec![(
        FacePoint {
            face: "孔1".into(),
            point: Vec3::new(0.0, 0.0, 1.0),
        },
        Classified::On {
            face: "孔1".into(),
            normal: Vec3::new(-1.0, 0.0, 0.0),
        },
    )];
    assert_eq!(
        cylinder_convexity(&cylinders[0], &on_axis),
        Convexity::Unknown
    );
    Ok(())
}

#[test]
fn near_tangential_normals_are_ignored() -> Result<(), sop_geometry::GeometryError> {
    // 余弦低于容差视为没有方向信息；这个绝对阈值与半径无关。
    let cylinders = read_cylinders(merged().to_string().as_bytes())?.cylinders;
    let tangential = vec![(
        FacePoint {
            face: "孔1".into(),
            point: Vec3::new(3.2, 0.0, 1.0),
        },
        Classified::On {
            face: "孔1".into(),
            normal: Vec3::new(0.0, 1.0, 0.0),
        },
    )];
    assert_eq!(
        cylinder_convexity(&cylinders[0], &tangential),
        Convexity::Unknown
    );
    Ok(())
}

#[test]
fn point_count_mismatch_is_rejected() -> Result<(), sop_geometry::GeometryError> {
    let cylinders = read_cylinders(merged().to_string().as_bytes())?.cylinders;
    let faces = read_face_points(topology().to_string().as_bytes())?;
    let short = read_classification(
        classification(&[("孔1", [-1.0, 0.0, 0.0])])
            .to_string()
            .as_bytes(),
    )?;
    assert!(convexities(&cylinders, &faces, &short).is_err());
    Ok(())
}
