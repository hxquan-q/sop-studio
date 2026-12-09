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

fn other_engine(digest: &str) -> Version {
    Version {
        step_digest: digest.into(),
        engine_version: "0.58.2".into(),
    }
}

fn vec3(v: [f64; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// 一个实例的合成测量：路径、零件名、包围盒两角、体积、世界姿态。
#[derive(Clone)]
struct Part {
    path: &'static str,
    component: &'static str,
    min: [f64; 3],
    max: [f64; 3],
    volume: Option<f64>,
    /// 没有几何体时测量不给包围盒。
    has_bbox: bool,
    /// 覆盖按包围盒中心推出的质心；`None` 表示用包围盒中心。
    centroid: Option<Vec3>,
    translation: Option<Vec3>,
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
            has_bbox: true,
            centroid: None,
            translation: None,
            rotation: None,
        }
    }

    /// 没有几何体：体积为 0，不给包围盒。
    fn empty(path: &'static str, component: &'static str) -> Self {
        let mut part = Self::new(path, component, [0.0; 3], [0.0; 3], 0.0);
        part.volume = Some(0.0);
        part.has_bbox = false;
        part
    }

    /// 质心与包围盒中心不同：零件内部几何变了而外形包围盒没变。
    fn centroid_at(mut self, centroid: [f64; 3]) -> Self {
        self.centroid = Some(vec3(centroid));
        self
    }

    fn rotated(mut self, rotation: [[f64; 3]; 3]) -> Self {
        self.rotation = Some(rotation);
        self
    }

    /// 有 placement。真实输出里平移与旋转同时给出，这里没指定旋转时补单位阵。
    fn placed(mut self, translation: [f64; 3]) -> Self {
        self.translation = Some(vec3(translation));
        self.rotation.get_or_insert(IDENTITY);
        self
    }
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// 从零件列表组装一版快照：实例树按同一路径生成，测量按包围盒与中心生成。
fn snapshot(digest: &str, parts: &[Part]) -> Result<Snapshot, Box<dyn std::error::Error>> {
    snapshot_with(version(digest), parts)
}

fn snapshot_with(version: Version, parts: &[Part]) -> Result<Snapshot, Box<dyn std::error::Error>> {
    scoped_snapshot(version, &[], parts)
}

fn scoped_snapshot(
    version: Version,
    scope: &[&str],
    parts: &[Part],
) -> Result<Snapshot, Box<dyn std::error::Error>> {
    let instances: Vec<Instance> = parts
        .iter()
        .map(|p| Instance {
            occurrence_id: p.path.into(),
            path: p.path.split('/').map(str::to_string).collect(),
            component_name: p.component.into(),
            world: sop_geometry::Xf3::IDENTITY,
            bodies: Vec::new(),
            first_placement: None,
        })
        .collect();
    let measured: Vec<OccurrenceProperties> = parts
        .iter()
        .map(|p| {
            let bbox = p.has_bbox.then(|| Aabb::new(vec3(p.min), vec3(p.max)));
            OccurrenceProperties {
                path: p.path.into(),
                bbox,
                centroid: p.centroid.or_else(|| bbox.map(|b| b.center())),
                volume: p.volume,
                translation: p.translation,
                rotation: p.rotation,
            }
        })
        .collect();
    Ok(Snapshot::new(version, scope, &instances, &measured)?)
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

    let changes = diff(&old, &new)?;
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

    let changes = diff(&old, &new)?;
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
    assert!(diff(&old, &new)?.is_empty());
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
    assert!(diff(&old, &new)?.is_empty());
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

    let changes = diff(&old, &new)?;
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

    let changes = diff(&old, &new)?;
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

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    Ok(())
}

#[test]
fn rotation_about_the_part_axis_is_moved() -> Result<(), Box<dyn std::error::Error>> {
    // 圆柱绕自身轴转 90°：包围盒与质心完全不变，只有世界姿态能看出来。
    let turn = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [54.0, 38.0, 30.0], 400.0)
            .placed([50.0, 34.0, 15.0]),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [54.0, 38.0, 30.0], 400.0)
            .placed([50.0, 34.0, 15.0])
            .rotated(turn),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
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
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [54.0, 38.0, 30.0], 400.0)
            .placed([46.0, 30.0, 0.0])
            .rotated(identity),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [54.0, 38.0, 30.0], 400.0)
            .placed([46.0, 30.0, 0.0])
            .rotated(turn),
    );
    let new = snapshot("sha256:new", &parts)?;
    assert!(diff(&old, &new)?.is_empty());
    Ok(())
}

#[test]
fn scaled_identity_rotation_is_not_a_change() -> Result<(), Box<dyn std::error::Error>> {
    // 带缩放的姿态矩阵：按列归一之后与单位阵相同，夹角必须恰为 0。
    let scaled = [[0.999, 0.0, 0.0], [0.0, 0.999, 0.0], [0.0, 0.0, 0.999]];
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0)
            .placed([50.0, 30.0, 0.0])
            .rotated(scaled),
    );
    let old = snapshot("sha256:old", &parts)?;
    let new = snapshot("sha256:new", &parts)?;
    assert!(diff(&old, &new)?.is_empty());
    Ok(())
}

#[test]
fn thirty_degree_rotation_reshaping_the_bbox_is_moved() -> Result<(), Box<dyn std::error::Error>> {
    // 长条绕 z 转 30°：世界包围盒的边长变了，但体积不变，这是转向而不是外形变化。
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let angle: f64 = std::f64::consts::PI / 6.0;
    let turn = [
        [angle.cos(), -angle.sin(), 0.0],
        [angle.sin(), angle.cos(), 0.0],
        [0.0, 0.0, 1.0],
    ];
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [46.0, 30.0, 0.0], [62.0, 38.0, 30.0], 400.0)
            .placed([46.0, 30.0, 0.0])
            .rotated(identity),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [50.0, 29.0, 0.0], [52.0, 51.0, 30.0], 400.0)
            .placed([46.0, 30.0, 0.0])
            .rotated(turn),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    Ok(())
}

#[test]
fn thirty_degree_rotation_with_new_ids_is_suspected() -> Result<(), Box<dyn std::error::Error>> {
    // 同样的转向再换了实例编号：包围盒边长对不上也不能否定指纹，体积一致即为疑似。
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let angle: f64 = std::f64::consts::PI / 6.0;
    let turn = [
        [angle.cos(), -angle.sin(), 0.0],
        [angle.sin(), angle.cos(), 0.0],
        [0.0, 0.0, 1.0],
    ];
    let old = snapshot(
        "sha256:old",
        &[
            Part::new("1/20", "销", [46.0, 30.0, 0.0], [62.0, 38.0, 30.0], 400.0)
                .placed([46.0, 30.0, 0.0])
                .rotated(identity),
        ],
    )?;
    let new = snapshot(
        "sha256:new",
        &[
            Part::new("1/40", "销", [50.0, 29.0, 0.0], [52.0, 51.0, 30.0], 400.0)
                .placed([46.0, 30.0, 0.0])
                .rotated(turn),
        ],
    )?;

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Suspected);
    Ok(())
}

#[test]
fn assembly_children_moving_do_not_shape_change_the_ancestors()
-> Result<(), Box<dyn std::error::Error>> {
    // 父实例的包围盒与体积按 descendants 汇总，子件一动它们就变；父实例只报姿态变化。
    let old = snapshot("sha256:old", &base())?;
    let mut parts = base();
    replace(
        &mut parts,
        "1/20",
        Part::new("1/20", "螺钉", [30.0, 5.0, 0.0], [40.0, 15.0, 25.0], 50.0),
    );
    // 父实例 1 的汇总量随之改变。
    replace(
        &mut parts,
        "1",
        Part::new("1", "总装", [0.0; 3], [110.0, 60.0, 25.0], 1050.0),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    assert_eq!(changes[0].old.as_ref().ok_or("缺少旧项")?.path, "1/20");
    Ok(())
}

#[test]
fn placement_translation_is_used_for_movement() -> Result<(), Box<dyn std::error::Error>> {
    // 板整体平移 30 mm，placement 平移随之改变：只报移位，不报外形变化。
    let mut parts = base();
    replace(
        &mut parts,
        "1/10",
        Part::new("1/10", "板", [0.0; 3], [100.0, 60.0, 20.0], 1000.0).placed([0.0, 0.0, 0.0]),
    );
    let old = snapshot("sha256:old", &parts)?;
    // 包围盒跟着平移，形状没变。
    replace(
        &mut parts,
        "1/10",
        Part::new("1/10", "板", [30.0, 0.0, 0.0], [130.0, 60.0, 20.0], 1000.0)
            .placed([30.0, 0.0, 0.0]),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    assert_eq!(changes[0].old.as_ref().ok_or("缺少旧项")?.path, "1/10");
    Ok(())
}

#[test]
fn child_moving_is_reported_only_on_the_child() -> Result<(), Box<dyn std::error::Error>> {
    // 螺钉挪了位置，父装配 1 的汇总量随之变化。父装配没有 placement，只报螺钉一条；
    // 父装配若误报，装配分支就会在汇总量上误判。
    let mut parts = base();
    replace(
        &mut parts,
        "1/20",
        Part::new("1/20", "螺钉", [5.0, 5.0, 0.0], [15.0, 15.0, 25.0], 50.0)
            .placed([5.0, 5.0, 0.0]),
    );
    replace(
        &mut parts,
        "1",
        Part::new("1", "总装", [0.0; 3], [100.0, 60.0, 20.0], 1000.0),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/20",
        Part::new("1/20", "螺钉", [30.0, 5.0, 0.0], [40.0, 15.0, 25.0], 50.0)
            .placed([30.0, 5.0, 0.0]),
    );
    replace(
        &mut parts,
        "1",
        Part::new("1", "总装", [0.0; 3], [100.0, 60.0, 25.0], 1000.0),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    assert_eq!(changes[0].old.as_ref().ok_or("缺少旧项")?.path, "1/20");
    Ok(())
}

#[test]
fn assembly_placement_translation_is_moved() -> Result<(), Box<dyn std::error::Error>> {
    // 装配实例的 placement 平移变了：只看姿态，报移位。
    let mut parts = base();
    replace(
        &mut parts,
        "1",
        Part::new("1", "总装", [0.0; 3], [100.0, 60.0, 20.0], 1000.0).placed([0.0, 0.0, 0.0]),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1",
        Part::new("1", "总装", [0.0; 3], [100.0, 60.0, 20.0], 1000.0).placed([50.0, 0.0, 0.0]),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Moved);
    assert_eq!(changes[0].old.as_ref().ok_or("缺少旧项")?.path, "1");
    Ok(())
}

#[test]
fn leaf_placement_unchanged_with_shifted_centroid_is_shape_changed()
-> Result<(), Box<dyn std::error::Error>> {
    // 放置没变，包围盒也没变，但质心偏了：零件内部几何动了，比如孔挪了位置。
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0)
            .placed([50.0, 30.0, 0.0])
            .centroid_at([54.0, 34.0, 15.0]),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0)
            .placed([50.0, 30.0, 0.0])
            .centroid_at([52.0, 36.0, 15.0]),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::ShapeChanged);
    Ok(())
}

/// 沿 z 镜像：第三列取反，行列式为负。
fn mirrored() -> [[f64; 3]; 3] {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]]
}

#[test]
fn mirroring_on_one_side_is_shape_changed_and_never_fingerprinted()
-> Result<(), Box<dyn std::error::Error>> {
    // 同一个路径上，新版镜像了：外形变化。同一对还要在换编号时不被指纹配上。
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0)
            .placed([50.0, 30.0, 0.0]),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0)
            .placed([50.0, 30.0, 0.0])
            .rotated(mirrored()),
    );
    let new = snapshot("sha256:new", &parts)?;
    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::ShapeChanged);

    // 换编号：镜像符号不同，不能按指纹配成疑似，只能一删一增。
    let old = snapshot(
        "sha256:old",
        &[
            Part::new("1/20", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0)
                .placed([50.0, 30.0, 0.0]),
        ],
    )?;
    let new = snapshot(
        "sha256:new",
        &[
            Part::new("1/40", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0)
                .placed([50.0, 30.0, 0.0])
                .rotated(mirrored()),
        ],
    )?;
    assert_eq!(
        diff(&old, &new)?.iter().map(|c| c.kind).collect::<Vec<_>>(),
        vec![ChangeKind::Removed, ChangeKind::Added]
    );
    Ok(())
}

#[test]
fn mirroring_an_assembly_is_shape_changed() -> Result<(), Box<dyn std::error::Error>> {
    // 装配实例只看姿态，镜像例外：翻转后是另一只手的件，报外形变化而不是移位。
    let mut parts = base();
    replace(
        &mut parts,
        "1",
        Part::new("1", "总装", [0.0; 3], [100.0, 60.0, 20.0], 1000.0).placed([0.0, 0.0, 0.0]),
    );
    let old = snapshot("sha256:old", &parts)?;
    replace(
        &mut parts,
        "1",
        Part::new("1", "总装", [0.0; 3], [100.0, 60.0, 20.0], 1000.0)
            .placed([0.0, 0.0, 0.0])
            .rotated(mirrored()),
    );
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::ShapeChanged);
    assert_eq!(changes[0].old.as_ref().ok_or("缺少旧项")?.path, "1");
    Ok(())
}

#[test]
fn empty_instances_do_not_fingerprint_pair() -> Result<(), Box<dyn std::error::Error>> {
    // 两个没有几何体的实例（体积 0、没有包围盒）不能靠指纹互相配对；两版转角超过容差时
    // 指纹只比体积，这里也不能因此配上。
    let quarter = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let old = snapshot(
        "sha256:old",
        &[Part::empty("1/20", "占位").placed([0.0, 0.0, 0.0])],
    )?;
    let new = snapshot(
        "sha256:new",
        &[Part::empty("1/40", "占位")
            .placed([0.0, 0.0, 0.0])
            .rotated(quarter)],
    )?;
    assert_eq!(
        diff(&old, &new)?.iter().map(|c| c.kind).collect::<Vec<_>>(),
        vec![ChangeKind::Removed, ChangeKind::Added]
    );
    Ok(())
}

#[test]
fn placement_on_one_side_only_is_rejected() -> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot("sha256:old", &base())?;
    let mut parts = base();
    replace(
        &mut parts,
        "1/30",
        Part::new("1/30", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0)
            .placed([50.0, 30.0, 0.0]),
    );
    let new = snapshot("sha256:new", &parts)?;
    assert!(diff(&old, &new).is_err());
    Ok(())
}

#[test]
fn half_a_placement_is_rejected() -> Result<(), Box<dyn std::error::Error>> {
    // 平移与旋转出自同一个矩阵，只有其中之一是测量错误，即使两侧缺得一样。
    let pin = Part::new("1/30", "销", [50.0, 30.0, 0.0], [58.0, 38.0, 30.0], 400.0);
    let only_rotation = pin.clone().rotated(IDENTITY);
    let mut only_translation = pin;
    only_translation.translation = Some(vec3([50.0, 30.0, 0.0]));
    for half in [only_rotation, only_translation] {
        let old = snapshot("sha256:old", std::slice::from_ref(&half))?;
        let new = snapshot("sha256:new", std::slice::from_ref(&half))?;
        assert!(diff(&old, &new).is_err());
    }
    Ok(())
}

#[test]
fn different_scopes_are_rejected() -> Result<(), Box<dyn std::error::Error>> {
    // 一版全量、一版只量了 1/20：范围差不能当成删除报出来。
    let whole = snapshot("sha256:old", &base())?;
    let screw: Vec<Part> = base().into_iter().filter(|p| p.path == "1/20").collect();
    let partial = scoped_snapshot(version("sha256:new"), &["1/20"], &screw)?;
    assert!(diff(&whole, &partial).is_err());

    // 同一组前缀换个顺序仍是同一范围。
    let two: Vec<Part> = base()
        .into_iter()
        .filter(|p| p.path == "1/10" || p.path == "1/20")
        .collect();
    let old = scoped_snapshot(version("sha256:old"), &["1/10", "1/20"], &two)?;
    let new = scoped_snapshot(version("sha256:new"), &["1/20", "1/10"], &two)?;
    assert!(diff(&old, &new)?.is_empty());
    Ok(())
}

#[test]
fn different_engine_versions_are_rejected() -> Result<(), Box<dyn std::error::Error>> {
    let old = snapshot_with(other_engine("sha256:old"), &base())?;
    let new = snapshot_with(version("sha256:new"), &base())?;
    assert!(diff(&old, &new).is_err());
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

    let changes = diff(&old, &new)?;
    assert_eq!(
        changes.iter().map(|c| c.kind).collect::<Vec<_>>(),
        vec![ChangeKind::Moved, ChangeKind::Moved]
    );
    Ok(())
}

#[test]
fn renumbered_parts_staying_in_place_are_suspected() -> Result<(), Box<dyn std::error::Error>> {
    // 两件同款螺钉原地换了编号，新旧路径无一对应：按位置就近配对，两条都是疑似。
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

    let changes = diff(&old, &new)?;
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
fn fingerprint_pairs_globally_nearest_first() -> Result<(), Box<dyn std::error::Error>> {
    // 旧 1/20@x0、1/30@x10；新 1/40@x9、1/50@x-12。
    // 按旧路径逐条就近，1/20 会先抢走离它最近的 1/40，把 1/30 留给 1/50；
    // 全局按 (距离, 旧路径, 新路径) 排序则先配 1/30↔1/40（距离 1），再配 1/20↔1/50（距离 12）。
    let part = |path, x: f64| Part::new(path, "螺钉", [x, 0.0, 0.0], [x + 10.0, 10.0, 25.0], 50.0);
    let old = snapshot("sha256:old", &[part("1/20", 0.0), part("1/30", 10.0)])?;
    let new = snapshot("sha256:new", &[part("1/40", 9.0), part("1/50", -12.0)])?;

    let changes = diff(&old, &new)?;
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
fn renumbered_part_with_the_same_shape_is_suspected() -> Result<(), Box<dyn std::error::Error>> {
    let mut parts = base();
    replace(
        &mut parts,
        "1/20",
        Part::new("1/21", "螺钉", [5.0, 5.0, 0.0], [15.0, 15.0, 25.0], 50.0),
    );
    let old = snapshot("sha256:old", &base())?;
    let new = snapshot("sha256:new", &parts)?;

    let changes = diff(&old, &new)?;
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
    let changes = diff(&old, &new)?;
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

    let changes = diff(&old, &new)?;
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
fn read_occurrence_properties_reads_world_translation() -> Result<(), Box<dyn std::error::Error>> {
    let output = json!([{
        "occurrence": 20,
        "path": [1, 20],
        "placement": {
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
        parsed[0].translation,
        Some(Vec3::new(10.0, 5.0, 0.0)),
        "平移取 matrix 最后一列"
    );
    Ok(())
}

#[test]
fn read_occurrence_properties_requires_a_path() -> Result<(), Box<dyn std::error::Error>> {
    // 没有几何体时 total 各字段为 null；path 是实例身份，缺失即输出错误，不退化成 occurrence 编号。
    let output = json!({
        "occurrence": 20,
        "total": {
            "volume_mm3": 0.0,
            "center_of_mass": null,
            "bbox": null
        }
    });
    assert!(read_occurrence_properties(output.to_string().as_bytes()).is_err());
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
            bodies: Vec::new(),
            first_placement: None,
        },
        Instance {
            occurrence_id: "1/10".into(),
            path: vec!["总装".into(), "板:1".into()],
            component_name: "板".into(),
            world: sop_geometry::Xf3::IDENTITY,
            bodies: Vec::new(),
            first_placement: None,
        },
    ];
    let measured = vec![OccurrenceProperties {
        path: "1".into(),
        bbox: None,
        centroid: None,
        volume: None,
        translation: None,
        rotation: None,
    }];
    assert!(Snapshot::new(version("sha256:old"), &[], &instances, &measured).is_err());
    Ok(())
}
