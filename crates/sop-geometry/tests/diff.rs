//! 受控 STEP 换版差异：按路径与指纹配对两版实例，判定新增、删除、移位与外形变化。

use serde_json::json;
use sop_geometry::{
    Aabb, ChangeKind, Instance, OccurrenceProperties, Snapshot, Vec3, Version, diff,
    read_occurrence_properties,
};

fn version(digest: &str) -> Version {
    Version {
        step_digest: digest.into(),
        engine_version: "0.58.1".into(),
    }
}

fn vec3(v: [f64; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// 一个实例的合成测量：路径、零件名、包围盒两角、体积。
#[derive(Clone)]
struct Part {
    path: &'static str,
    component: &'static str,
    min: [f64; 3],
    max: [f64; 3],
    volume: Option<f64>,
    rotation: Option<[[f64; 3]; 3]>,
}

impl Part {
    fn new(
        path: &'static str,
        component: &'static str,
        min: [f64; 3],
        max: [f64; 3],
        volume: f64,
    ) -> Self {
        Self {
            path,
            component,
            min,
            max,
            volume: Some(volume),
            rotation: None,
        }
    }

    fn rotated(mut self, rotation: [[f64; 3]; 3]) -> Self {
        self.rotation = Some(rotation);
        self
    }
}

/// 从零件列表组装一版快照：实例树按同一路径生成，测量按包围盒与中心生成。
fn snapshot(digest: &str, parts: &[Part]) -> Result<Snapshot, Box<dyn std::error::Error>> {
    let instances: Vec<Instance> = parts
        .iter()
        .map(|p| Instance {
            occurrence_id: p.path.into(),
            path: p.path.split('/').map(str::to_string).collect(),
            component_name: p.component.into(),
            world: sop_geometry::Xf3::IDENTITY,
        })
        .collect();
    let measured: Vec<OccurrenceProperties> = parts
        .iter()
        .map(|p| {
            let bbox = Aabb::new(vec3(p.min), vec3(p.max));
            OccurrenceProperties {
                path: p.path.into(),
                bbox: Some(bbox),
                centroid: Some(bbox.center()),
                volume: p.volume,
                rotation: p.rotation,
            }
        })
        .collect();
    Ok(Snapshot::new(version(digest), &instances, &measured)?)
}

/// 总装下面一块带螺钉和销的板。
fn base() -> Vec<Part> {
    vec![
        Part::new("1", "总装", [0.0; 3], [100.0, 60.0, 20.0], 1000.0),
        Part::new("1/10", "板", [0.0; 3], [100.0, 60.0, 20.0], 1000.0),
        Part::new("1/20", "螺钉", [5.0, 5.0, 0.0], [15.0, 15.0, 25.0], 50.0),
        Part::new("1/30", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0),
    ]
}

/// 按路径替换一项。
fn replace(parts: &mut [Part], path: &str, part: Part) {
    if let Some(slot) = parts.iter_mut().find(|p| p.path == path) {
        *slot = part;
    }
}

#[test]
fn added_and_removed_instances_are_reported_with_both_versions()
-> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot("sha256:old", &base())?;
    let mut parts = base();
    parts.retain(|p| p.path != "1/30");
    parts.push(Part::new(
        "1/40",
        "支架",
        [70.0, 0.0, 0.0],
        [80.0, 10.0, 10.0],
        120.0,
    ));
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].kind, ChangeKind::Removed);
    assert_eq!(changes[0].old.as_ref().ok_or("缺少旧项")?.path, "1/30");
    assert!(changes[0].new.is_none());
    assert_eq!(changes[0].old_version.step_digest, "sha256:old");
    assert_eq!(changes[0].new_version.step_digest, "sha256:new");

    assert_eq!(changes[1].kind, ChangeKind::Added);
    assert_eq!(changes[1].new.as_ref().ok_or("缺少新项")?.path, "1/40");
    assert!(changes[1].old.is_none());
    Ok(())
}

#[test]
fn translation_beyond_tolerance_is_moved() -> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot("sha256:old", &base())?;
    let mut parts = base();
    replace(
        &mut parts,
        "1/20",
        Part::new("1/20", "螺钉", [30.0, 5.0, 0.0], [40.0, 15.0, 25.0], 50.0),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    assert_eq!(changes[0].old.as_ref().ok_or("缺少旧项")?.path, "1/20");
    assert_eq!(changes[0].new.as_ref().ok_or("缺少新项")?.path, "1/20");
    Ok(())
}

#[test]
fn identical_versions_produce_no_changes() -> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot("sha256:old", &base())?;
    let new = snapshot("sha256:new", &base())?;
    assert!(diff(&old, &new).is_empty());
    Ok(())
}

#[test]
fn tolerance_hides_submicron_shift() -> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot("sha256:old", &base())?;
    let mut parts = base();
    // 平移 5e-4 mm，低于 POSITION_TOL。
    replace(
        &mut parts,
        "1/20",
        Part::new(
            "1/20",
            "螺钉",
            [5.0005, 5.0, 0.0],
            [15.0005, 15.0, 25.0],
            50.0,
        ),
    );
    let new = snapshot("sha256:new", &parts)?;
    assert!(diff(&old, &new).is_empty());
    Ok(())
}

#[test]
fn bbox_size_change_is_shape_changed() -> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot("sha256:old", &base())?;
    let mut parts = base();
    replace(
        &mut parts,
        "1/10",
        Part::new("1/10", "板", [0.0; 3], [100.0, 60.0, 25.0], 1000.0),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::ShapeChanged);
    Ok(())
}

#[test]
fn volume_change_at_same_bbox_is_shape_changed() -> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot("sha256:old", &base())?;
    let mut parts = base();
    replace(
        &mut parts,
        "1/10",
        Part::new("1/10", "板", [0.0; 3], [100.0, 60.0, 20.0], 900.0),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::ShapeChanged);
    Ok(())
}

#[test]
fn ninety_degree_rotation_is_moved_not_reshaped() -> Result<(), Box<dyn std::error::Error>> {
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [62.0, 38.0, 30.0], 400.0),
    );
    let old = snapshot("sha256:old", &parts)?;
    // 长条绕 z 转 90°：包围盒中心不动，x/y 边长互换，体积不变。
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [50.0, 26.0, 0.0], [58.0, 42.0, 30.0], 400.0),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    Ok(())
}

#[test]
fn rotation_about_the_part_axis_is_moved() -> Result<(), Box<dyn std::error::Error>> {
    // 圆柱绕自身轴转 90°：包围盒与质心完全不变，只有世界姿态能看出来。
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let turn = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [54.0, 38.0, 30.0], 400.0).rotated(identity),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [54.0, 38.0, 30.0], 400.0).rotated(turn),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    Ok(())
}

#[test]
fn rotation_within_tolerance_is_ignored() -> Result<(), Box<dyn std::error::Error>> {
    // 绕 z 转 1e-5 rad，低于 ROTATION_TOL：按矩阵投影算出的夹角约为 1e-5。
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let tiny: f64 = 1e-5;
    let turn = [
        [tiny.cos(), -tiny.sin(), 0.0],
        [tiny.sin(), tiny.cos(), 0.0],
        [0.0, 0.0, 1.0],
    ];
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [54.0, 38.0, 30.0], 400.0).rotated(identity),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [54.0, 38.0, 30.0], 400.0).rotated(turn),
    );
    let new = snapshot("sha256:new", &parts)?;
    assert!(diff(&old, &new).is_empty());
    Ok(())
}

#[test]
fn same_part_at_the_same_path_swapping_positions_is_moved() -> Result<(), Box<dyn std::error::Error>>
{
    // 两块同款板仍在各自路径上换位置：路径配对优先，只报移位。
    let mut parts = vec![
        Part::new("1/10", "板", [0.0; 3], [100.0, 60.0, 20.0], 1000.0),
        Part::new("1/20", "板", [200.0, 0.0, 0.0], [300.0, 60.0, 20.0], 1000.0),
    ];
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/10",
        Part::new("1/10", "板", [200.0, 0.0, 0.0], [300.0, 60.0, 20.0], 1000.0),
    );
    replace(
        &mut parts,
        "1/20",
        Part::new("1/20", "板", [0.0; 3], [100.0, 60.0, 20.0], 1000.0),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    assert_eq!(
        changes.iter().map(|c| c.kind).collect::<Vec<_>>(),
        vec![ChangeKind::Moved, ChangeKind::Moved]
    );
    Ok(())
}

#[test]
fn swapping_identical_parts_under_new_ids_is_suspected() -> Result<(), Box<dyn std::error::Error>> {
    // 两件同款螺钉互换位置且编号全变，新旧路径无一对应：按位置就近配对，两条都是疑似。
    let part = |path, min: [f64; 3], max: [f64; 3]| Part::new(path, "螺钉", min, max, 50.0);
    let old = snapshot(
        "sha256:old",
        &[
            part("1/20", [5.0, 5.0, 0.0], [15.0, 15.0, 25.0]),
            part("1/30", [45.0, 5.0, 0.0], [55.0, 15.0, 25.0]),
        ],
    )?;
    let new = snapshot(
        "sha256:new",
        &[
            part("1/40", [45.0, 5.0, 0.0], [55.0, 15.0, 25.0]),
            part("1/50", [5.0, 5.0, 0.0], [15.0, 15.0, 25.0]),
        ],
    )?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c.kind == ChangeKind::Suspected));
    // 就近配对：原地换了编号的那两件配上，1/20 ↔ 1/50，1/30 ↔ 1/40。
    assert_eq!(
        changes
            .iter()
            .map(|c| (
                c.old.as_ref().map_or("", |i| i.path.as_str()),
                c.new.as_ref().map_or("", |i| i.path.as_str()),
            ))
            .collect::<Vec<_>>(),
        vec![("1/20", "1/50"), ("1/30", "1/40")]
    );
    Ok(())
}

#[test]
fn fingerprint_pairs_by_nearest_position_not_by_path_order()
-> Result<(), Box<dyn std::error::Error>> {
    // 两件同款螺钉编号全变，若按路径顺序会配成 1/20↔1/40（横跨整个零件）。
    // 按位置贪心配对，1/20 与离它最近的 1/50 配上，1/30 与 1/40 配上。
    let part = |path, min: [f64; 3], max: [f64; 3]| Part::new(path, "螺钉", min, max, 50.0);
    let old = snapshot(
        "sha256:old",
        &[
            part("1/20", [0.0, 0.0, 0.0], [10.0, 10.0, 25.0]),
            part("1/30", [80.0, 0.0, 0.0], [90.0, 10.0, 25.0]),
        ],
    )?;
    let new = snapshot(
        "sha256:new",
        &[
            part("1/40", [82.0, 0.0, 0.0], [92.0, 10.0, 25.0]),
            part("1/50", [2.0, 0.0, 0.0], [12.0, 10.0, 25.0]),
        ],
    )?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c.kind == ChangeKind::Suspected));
    assert_eq!(
        changes
            .iter()
            .map(|c| (
                c.old.as_ref().map_or("", |i| i.path.as_str()),
                c.new.as_ref().map_or("", |i| i.path.as_str()),
            ))
            .collect::<Vec<_>>(),
        vec![("1/20", "1/50"), ("1/30", "1/40")]
    );
    Ok(())
}

#[test]
fn renamed_part_with_the_same_shape_is_suspected() -> Result<(), Box<dyn std::error::Error>> {
    let mut parts = base();
    replace(
        &mut parts,
        "1/20",
        Part::new("1/21", "螺钉", [5.0, 5.0, 0.0], [15.0, 15.0, 25.0], 50.0),
    );
    let old = snapshot("sha256:old", &base())?;
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    assert_eq!(changes.len(), 1);
    let change = &changes[0];
    assert_eq!(change.kind, ChangeKind::Suspected);
    assert_eq!(change.old.as_ref().ok_or("缺少旧项")?.path, "1/20");
    assert_eq!(change.new.as_ref().ok_or("缺少新项")?.path, "1/21");
    Ok(())
}

#[test]
fn same_name_different_shape_is_not_a_fingerprint_match() -> Result<(), Box<dyn std::error::Error>>
{
    let old = snapshot(
        "sha256:old",
        &[Part::new(
            "1/20",
            "螺钉",
            [5.0, 5.0, 0.0],
            [15.0, 15.0, 25.0],
            50.0,
        )],
    )?;
    let new = snapshot(
        "sha256:new",
        &[Part::new(
            "1/40",
            "螺钉",
            [5.0, 5.0, 0.0],
            [15.0, 15.0, 30.0],
            60.0,
        )],
    )?;
    let changes = diff(&old, &new);
    assert_eq!(
        changes.iter().map(|c| c.kind).collect::<Vec<_>>(),
        vec![ChangeKind::Removed, ChangeKind::Added]
    );
    Ok(())
}

#[test]
fn changes_are_sorted_by_path() -> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot("sha256:old", &base())?;
    let mut parts = base();
    replace(
        &mut parts,
        "1/10",
        Part::new("1/10", "板", [0.0; 3], [100.0, 60.0, 25.0], 1000.0),
    );
    parts.retain(|p| p.path != "1/30");
    parts.push(Part::new(
        "1/15",
        "支架",
        [50.0, 30.0, 0.0],
        [58.0, 38.0, 30.0],
        400.0,
    ));
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new);
    let ordered: Vec<(ChangeKind, &str)> = changes
        .iter()
        .map(|c| {
            let path = c
                .old
                .as_ref()
                .or(c.new.as_ref())
                .map_or("", |i| i.path.as_str());
            (c.kind, path)
        })
        .collect();
    assert_eq!(
        ordered,
        vec![
            (ChangeKind::ShapeChanged, "1/10"),
            (ChangeKind::Added, "1/15"),
            (ChangeKind::Removed, "1/30"),
        ]
    );
    Ok(())
}

#[test]
fn read_occurrence_properties_parses_results_array() -> Result<(), Box<dyn std::error::Error>> {
    let output = json!([
        {
            "occurrence": 20,
            "name": "螺钉:1",
            "path": [1, 20],
            "coordinate_frame": "world",
            "descendants": false,
            "placement_count": 1,
            "body_count": 1,
            "bodies": [],
            "total": {
                "open_bodies_skipped": 0,
                "volume_mm3": 50.0,
                "area_mm2": 120.0,
                "mass_g": 0.4,
                "center_of_mass": [10.0, 10.0, 12.5],
                "first_moment_g_mm": [4.0, 4.0, 5.0],
                "inertia_g_mm2": null,
                "principal_moments_g_mm2": null,
                "principal_axes": null,
                "bbox": {"min": [5.0, 5.0, 0.0], "max": [15.0, 15.0, 25.0]},
                "faces": 6,
                "edges": 12,
                "vertices": 8
            },
            "warnings": [],
            "unmeasured_bodies": []
        }
    ]);
    let parsed = read_occurrence_properties(output.to_string().as_bytes())?;
    assert_eq!(parsed.len(), 1);
    let item = &parsed[0];
    assert_eq!(item.path, "1/20");
    assert_eq!(
        item.bbox,
        Some(Aabb::new(
            Vec3::new(5.0, 5.0, 0.0),
            Vec3::new(15.0, 15.0, 25.0)
        ))
    );
    assert_eq!(item.centroid, Some(Vec3::new(10.0, 10.0, 12.5)));
    assert_eq!(item.volume, Some(50.0));
    Ok(())
}

#[test]
fn read_occurrence_properties_reads_world_rotation() -> Result<(), Box<dyn std::error::Error>> {
    let output = json!([{
        "occurrence": 20,
        "path": [1, 20],
        "placement": {
            "in_parent": {
                "position": [0.0, 0.0, 0.0],
                "axis": [0.0, 0.0, 1.0],
                "angle_deg": 0.0,
                "matrix": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
            },
            "world": {
                "position": [10.0, 5.0, 0.0],
                "axis": [0.0, 0.0, 1.0],
                "angle_deg": 90.0,
                "matrix": [[0.0, -1.0, 0.0, 10.0], [1.0, 0.0, 0.0, 5.0], [0.0, 0.0, 1.0, 0.0]]
            }
        }
    }]);
    let parsed = read_occurrence_properties(output.to_string().as_bytes())?;
    assert_eq!(
        parsed[0].rotation,
        Some([[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]])
    );
    Ok(())
}

#[test]
fn read_occurrence_properties_tolerates_missing_fields() -> Result<(), Box<dyn std::error::Error>> {
    // 0.58 之前的输出没有 volume_mm3；没有几何体时 total.bbox 与质心为 null。
    let output = json!({
        "occurrence": 20,
        "path": [1, 20],
        "total": {
            "center_of_mass": null,
            "bbox": null
        }
    });
    let parsed = read_occurrence_properties(output.to_string().as_bytes())?;
    assert_eq!(parsed[0].bbox, None);
    assert_eq!(parsed[0].centroid, None);
    assert_eq!(parsed[0].volume, None);
    Ok(())
}

#[test]
fn snapshot_requires_a_measurement_per_instance() -> Result<(), Box<dyn std::error::Error>> {
    let instances = vec![
        Instance {
            occurrence_id: "1".into(),
            path: vec!["总装".into()],
            component_name: "总装".into(),
            world: sop_geometry::Xf3::IDENTITY,
        },
        Instance {
            occurrence_id: "1/10".into(),
            path: vec!["总装".into(), "板:1".into()],
            component_name: "板".into(),
            world: sop_geometry::Xf3::IDENTITY,
        },
    ];
    let measured = vec![OccurrenceProperties {
        path: "1".into(),
        bbox: None,
        centroid: None,
        volume: None,
        rotation: None,
    }];
    assert!(Snapshot::new(version("sha256:old"), &instances, &measured).is_err());
    Ok(())
}
