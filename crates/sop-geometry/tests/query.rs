//! 事实查询层的筛选与汇总。

use sop_geometry::{
    Aabb, AxialCheck, Condition, Convexity, Feature, Fit, FitBands, FitCounts, Provenance, Ray,
    Role, Vec3, coaxial_groups, matches, select, summary,
};

fn feature(
    occurrence: &str,
    radius: f64,
    convexity: Convexity,
    origin: Vec3,
    extent: Option<(f64, f64)>,
) -> Feature {
    Feature {
        axis: Ray {
            origin,
            direction: Vec3::new(0.0, 0.0, 1.0),
        },
        radius,
        extent,
        convexity,
        provenance: Provenance {
            step_digest: "sha256:ddd".into(),
            engine_version: "0.58.1".into(),
            occurrence: occurrence.into(),
            body: "件".into(),
            faces: vec![format!("面{occurrence}")],
        },
    }
}

/// 两块板各一孔、一根穿过两者的轴，另有一处孤立孔。
fn assembly() -> Vec<Feature> {
    vec![
        feature(
            "10",
            3.2,
            Convexity::Concave,
            Vec3::new(0.0, 0.0, 0.0),
            Some((0.0, 5.0)),
        ),
        feature(
            "10/20",
            3.2,
            Convexity::Concave,
            Vec3::new(0.0, 0.0, 8.0),
            Some((0.0, 5.0)),
        ),
        feature(
            "10/30",
            3.0,
            Convexity::Convex,
            Vec3::new(0.0, 0.0, 0.0),
            Some((0.0, 12.0)),
        ),
        feature(
            "101",
            8.0,
            Convexity::Concave,
            Vec3::new(50.0, 0.0, 0.0),
            None,
        ),
        feature(
            "10/40",
            4.0,
            Convexity::Unknown,
            Vec3::new(0.0, 20.0, 0.0),
            None,
        ),
    ]
}

#[test]
fn instance_prefix_matches_whole_segments() {
    let facts = assembly();
    let groups = coaxial_groups(&facts);
    let under_10 = select(&facts, &groups, &Condition::Instance("10".into()));
    assert_eq!(under_10, vec![0, 1, 2, 4]);
    assert!(!matches(
        &facts,
        &groups,
        &Condition::Instance("10".into()),
        3
    ));
    assert!(!matches(
        &facts,
        &groups,
        &Condition::Instance("1".into()),
        0
    ));
}

#[test]
fn filters_combine_with_all_any_and_not() {
    let facts = assembly();
    let groups = coaxial_groups(&facts);
    let small_holes = Condition::All(vec![
        Condition::Role(Role::Hole),
        Condition::Radius {
            min: None,
            max: Some(3.5),
        },
    ]);
    assert_eq!(select(&facts, &groups, &small_holes), vec![0, 1]);

    let not_hole = Condition::Not(Box::new(Condition::Role(Role::Hole)));
    assert_eq!(select(&facts, &groups, &not_hole), vec![2, 4]);

    let wide = Condition::Any(vec![
        Condition::Radius {
            min: Some(7.0),
            max: None,
        },
        Condition::Role(Role::Shaft),
    ]);
    assert_eq!(select(&facts, &groups, &wide), vec![2, 3]);

    // 空 All 为真，空 Any 为假。
    assert_eq!(select(&facts, &groups, &Condition::All(vec![])).len(), 5);
    assert!(select(&facts, &groups, &Condition::Any(vec![])).is_empty());
}

#[test]
fn coaxial_and_group_filters() {
    let facts = assembly();
    let groups = coaxial_groups(&facts);
    assert_eq!(groups.len(), 3);

    let coaxial = select(&facts, &groups, &Condition::CoaxialWith(0));
    assert_eq!(coaxial, vec![0, 1, 2]);

    let in_first = select(&facts, &groups, &Condition::InGroup(0));
    assert_eq!(in_first, vec![0, 1, 2]);
    // 越界下标不匹配。
    assert!(!matches(&facts, &groups, &Condition::InGroup(9), 0));
    assert!(!matches(&facts, &groups, &Condition::CoaxialWith(9), 0));
}

#[test]
fn axis_inside_box_uses_extent_when_present() {
    let facts = assembly();
    let groups = coaxial_groups(&facts);
    // 只罩住板 A 那一段 z 0..5：轴 10/30 伸到 z=12，整段不在盒内。
    let plate_a = Aabb::new(Vec3::new(-4.0, -4.0, -1.0), Vec3::new(4.0, 4.0, 5.5));
    assert_eq!(
        select(&facts, &groups, &Condition::AxisInside(plate_a)),
        vec![0]
    );
    // 无区间的孤立孔只按原点判断。
    let far = Aabb::new(Vec3::new(49.0, -1.0, -1.0), Vec3::new(51.0, 1.0, 1.0));
    assert_eq!(
        select(&facts, &groups, &Condition::AxisInside(far)),
        vec![3]
    );
}

#[test]
fn summary_counts_scope_and_finds_fastener_joint() -> Result<(), Box<dyn std::error::Error>> {
    let facts = assembly();
    let groups = coaxial_groups(&facts);
    let found = summary(&facts, &groups, &["10"], FitBands::default())?;

    // 范围内：两块板的孔、一根轴，以及凸凹未知的一根。
    assert_eq!(found.holes, 2);
    assert_eq!(found.shafts, 1);
    assert_eq!(found.unknown, 1);
    assert_eq!(found.groups, 2);

    // 轴同时与两个孔的区间重叠，两条配合都是间隙配合。
    let joint = found.joints.first().ok_or("缺少紧固接头")?;
    assert_eq!(joint.shaft, 2);
    assert_eq!(joint.holes, vec![0, 1]);
    assert_eq!(found.fits.clearance, 2);
    assert_eq!(found.fits.unverified, 0);
    Ok(())
}

#[test]
fn summary_marks_pairs_without_extent() -> Result<(), Box<dyn std::error::Error>> {
    let facts = vec![
        feature(
            "10",
            3.2,
            Convexity::Concave,
            Vec3::new(0.0, 0.0, 0.0),
            None,
        ),
        feature("20", 3.0, Convexity::Convex, Vec3::new(0.0, 0.0, 0.0), None),
    ];
    let groups = coaxial_groups(&facts);
    let found = summary(&facts, &groups, &[], FitBands::default())?;
    assert_eq!(
        found.fits,
        FitCounts {
            clearance: 1,
            line: 0,
            interference: 0,
            unverified: 1
        }
    );
    // 缺区间的配合不算"穿过"，不产生接头。
    assert!(found.joints.is_empty());
    Ok(())
}

#[test]
fn disjoint_axial_intervals_are_not_paired() -> Result<(), Box<dyn std::error::Error>> {
    let facts = vec![
        feature(
            "10",
            3.2,
            Convexity::Concave,
            Vec3::new(0.0, 0.0, 0.0),
            Some((0.0, 5.0)),
        ),
        feature(
            "20",
            3.0,
            Convexity::Convex,
            Vec3::new(0.0, 0.0, 40.0),
            Some((0.0, 5.0)),
        ),
    ];
    let groups = coaxial_groups(&facts);
    let found = summary(&facts, &groups, &[], FitBands::default())?;
    assert_eq!(found.fits, FitCounts::default());
    assert!(found.joints.is_empty());
    Ok(())
}

#[test]
fn reversed_shaft_axis_overlaps_by_parameter_sign() -> Result<(), Box<dyn std::error::Error>> {
    // 轴与孔共线但方向相反：轴局部参数 0..5 从 z=8 向 -z 延伸，正好覆盖孔 0..5 之外的板 B。
    let mut facts = assembly();
    let mut reversed = feature(
        "10/30",
        3.0,
        Convexity::Convex,
        Vec3::new(0.0, 0.0, 13.0),
        Some((0.0, 13.0)),
    );
    reversed.axis.direction = Vec3::new(0.0, 0.0, -1.0);
    facts[2] = reversed;
    let groups = coaxial_groups(&facts);
    let found = summary(&facts, &groups, &[], FitBands::default())?;
    let joint = found.joints.first().ok_or("缺少紧固接头")?;
    assert_eq!(joint.holes, vec![0, 1]);
    Ok(())
}

#[test]
fn fits_record_reports_axial_check() -> Result<(), Box<dyn std::error::Error>> {
    let facts = assembly();
    let groups = coaxial_groups(&facts);
    let records = sop_geometry::fits(&facts, &groups, FitBands::default())?;
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|r| r.axial == AxialCheck::Overlapping));
    assert!(records.iter().all(|r| r.fit == Fit::Clearance));
    assert!(records.iter().all(|r| r.overlap.is_some()));
    Ok(())
}
