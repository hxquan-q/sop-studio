//! 先在同一装入方向的垂面内统一排序，再按可读间距分图。分图不改变路线。
use super::*;

#[derive(Deserialize, serde::Serialize, Copy, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub(in crate::mcp) enum Strategy {
    #[default]
    CenterOut,
    CrossBalanced,
}

pub(in crate::mcp) struct Options {
    pub page: usize,
    pub strategy: Strategy,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    group_id: usize,
    basis: String,
    hosts: Vec<String>,
    view_direction: [f64; 3],
    point_count: usize,
    points: Vec<[f64; 3]>,
    point_occurrences: Vec<String>,
}

struct Step {
    occurrence: String,
    point: [f64; 3],
    xy: [f64; 2],
    radius: f64,
    number: usize,
    band: usize,
    opposite_previous: Option<bool>,
}

impl Step {
    fn radius_um(&self) -> i64 {
        (self.radius * 1000.).round() as i64
    }
}

struct Plan {
    group: Group,
    tiles: Vec<Tile>,
    summary: Value,
}

struct Tile {
    target: [f64; 3],
    height_mm: f64,
    steps: Vec<Step>,
}

fn bounds(steps: &[Step]) -> ([f64; 2], [f64; 2]) {
    let mut lo = steps[0].xy;
    let mut hi = lo;
    for s in steps {
        for k in 0..2 {
            lo[k] = lo[k].min(s.xy[k]);
            hi[k] = hi[k].max(s.xy[k]);
        }
    }
    (
        [0, 1].map(|k| (hi[k] + lo[k]) * 0.5),
        [0, 1].map(|k| hi[k] - lo[k]),
    )
}

fn world(origin: [f64; 3], axes: [[f64; 3]; 2], xy: [f64; 2]) -> [f64; 3] {
    [0, 1, 2].map(|k| origin[k] + axes[0][k] * xy[0] + axes[1][k] * xy[1])
}

const SIDE: u32 = 1600;
fn tiles(mut steps: Vec<Step>, origin: [f64; 3], axes: [[f64; 3]; 2], out: &mut Vec<Tile>) {
    let (mid, span) = bounds(&steps);
    let dim = usize::from(span[1] > span[0]);
    let height_mm = (span[dim] * 1.12).max(20.);
    // 42×24 徽标，另留出白边和相机取整的余量。
    let threshold = height_mm * 50. / f64::from(SIDE);
    let crowded = steps.iter().enumerate().any(|(i, s)| {
        steps[..i]
            .iter()
            .any(|t| (s.xy[0] - t.xy[0]).abs().max((s.xy[1] - t.xy[1]).abs()) < threshold)
    });
    if crowded || steps.len() > 96 {
        steps.sort_by(|a, b| a.xy[dim].total_cmp(&b.xy[dim]));
        let rest = steps.split_off(steps.len() / 2);
        tiles(steps, origin, axes, out);
        tiles(rest, origin, axes, out);
    } else {
        steps.sort_by_key(|s| s.number);
        out.push(Tile {
            target: world(origin, axes, mid),
            height_mm,
            steps,
        });
    }
}

fn cross_order(steps: &mut [Step], center: [f64; 2]) -> usize {
    let width_um = steps[steps.len() - 1].radius_um() / 40;
    let mut band = 0;
    let mut start = 0;
    while start < steps.len() {
        band += 1;
        let end = start
            + steps[start..]
                .iter()
                .take(8)
                .take_while(|s| s.radius_um() - steps[start].radius_um() <= width_um)
                .count();
        for s in &mut steps[start..end] {
            s.band = band;
        }
        for i in start.max(1)..end {
            if steps[i - 1].radius_um() == 0 {
                continue;
            }
            let prev = &steps[i - 1];
            let cosine = |s: &Step| {
                let dot = (prev.xy[0] - center[0]) * (s.xy[0] - center[0])
                    + (prev.xy[1] - center[1]) * (s.xy[1] - center[1]);
                dot / (prev.radius * s.radius)
            };
            let mut best = i;
            let mut min = cosine(&steps[i]);
            for (j, candidate) in steps.iter().enumerate().take(end).skip(i + 1) {
                let score = cosine(candidate);
                if score < min - 1e-12 {
                    (best, min) = (j, score);
                }
            }
            // 取走候选后保留其余点的原序，下一次同分仍按半径和路径选。
            steps[i..=best].rotate_right(1);
        }
        start = end;
    }
    band
}

fn plan(row: &Value, strategy: Strategy) -> Result<Plan, RenderError> {
    let group = Group::deserialize(row).map_err(|e| RenderError::Protocol(e.to_string()))?;
    if group.basis != "headSide" || group.hosts.is_empty() {
        return Err(RenderError::Invalid(
            "缺少同一被装件及明确的杆头方向，不能推导紧固路线".into(),
        ));
    }
    if !(2..=999).contains(&group.point_count)
        || group.points.len() != group.point_count
        || group.point_occurrences.len() != group.point_count
    {
        return Err(RenderError::Invalid(
            "需要同组 2 至 999 个完整的杆件位置和实例路径".into(),
        ));
    }
    let axes = sop_render::view_axes(group.view_direction);
    let origin = group.points[0];
    let mut steps = Vec::<Step>::new();
    for (&point, path) in group.points.iter().zip(&group.point_occurrences) {
        let xy = axes.map(|axis| {
            (0..3)
                .map(|i| (point[i] - origin[i]) * axis[i])
                .sum::<f64>()
        });
        if steps
            .iter()
            .any(|s| s.occurrence == *path || (s.xy[0] - xy[0]).hypot(s.xy[1] - xy[1]) <= 0.1)
        {
            return Err(RenderError::Invalid(
                "紧固件实例重复或孔轴投影重合，请先核对装配组".into(),
            ));
        }
        steps.push(Step {
            occurrence: path.clone(),
            point,
            xy,
            radius: 0.,
            number: 0,
            band: 0,
            opposite_previous: None,
        });
    }
    let (center, _) = bounds(&steps);
    for s in &mut steps {
        s.radius = (s.xy[0] - center[0]).hypot(s.xy[1] - center[1]);
    }
    // 与孔层核对一致，按微米分辨率打破相机旋转引入的等距浮点误差。
    steps.sort_by(|a, b| {
        a.radius_um()
            .cmp(&b.radius_um())
            .then_with(|| a.occurrence.cmp(&b.occurrence))
    });
    let band_count = match strategy {
        Strategy::CenterOut => 0,
        Strategy::CrossBalanced => cross_order(&mut steps, center),
    };
    let mut opposite_count = 0;
    let mut previous: Option<[f64; 2]> = None;
    for (i, s) in steps.iter_mut().enumerate() {
        s.number = i + 1;
        let vector = (s.radius_um() != 0).then(|| [0, 1].map(|k| (s.xy[k] - center[k]) / s.radius));
        s.opposite_previous = previous
            .zip(vector)
            .map(|(a, b)| a[0] * b[0] + a[1] * b[1] < -1e-12);
        previous = vector;
        opposite_count += usize::from(s.opposite_previous == Some(true));
    }
    let mut pages = Vec::new();
    tiles(steps, origin, axes, &mut pages);
    pages.sort_by_key(|t| t.steps[0].number);
    let summary = json!({
        "strategy": strategy, "total": group.point_count, "center": world(origin, axes, center),
        "pageCount": pages.len(), "oppositeCount": opposite_count, "bandCount": band_count,
    });
    Ok(Plan {
        group,
        tiles: pages,
        summary,
    })
}

pub(in crate::mcp) fn summary(row: &Value, strategy: Strategy) -> Result<Value, RenderError> {
    Ok(plan(row, strategy)?.summary)
}

pub(in crate::mcp) fn numbers(
    row: &Value,
    strategy: Strategy,
) -> Result<std::collections::HashMap<String, usize>, RenderError> {
    if row["pointCount"] == 1 {
        return Ok(Default::default());
    }
    Ok(plan(row, strategy)?
        .tiles
        .into_iter()
        .flat_map(|t| t.steps)
        .map(|s| (s.occurrence, s.number))
        .collect())
}

pub(in crate::mcp) fn render(
    renderer: &mut Renderer,
    origin: Origin<'_>,
    row: &Value,
    inspection_id: &str,
    options: Options,
) -> Result<(Value, StudioArtifact, Vec<u8>), RenderError> {
    let Options { page, strategy } = options;
    let Plan {
        group: g,
        tiles,
        summary: mut result,
    } = plan(row, strategy)?;
    let tile = tiles
        .get(page)
        .ok_or_else(|| RenderError::Invalid("编号图页码超出范围，请按 next 续取".into()))?;
    let (name, rule) = match strategy {
        Strategy::CenterOut => ("中心向外", "按半径递增，精确至 0.001 mm 后同距按实例路径。"),
        Strategy::CrossBalanced => (
            "中心向外交叉",
            "按半径递增分带，每带最多 8 颗，带内半径差不超过全组最大半径的 2.5%。首颗不变，此后在当前带优先选与上一颗夹角最大的点，超过 90° 记为对侧。",
        ),
    };
    let intent = format!(
        "紧固路线草稿 · {name} · 组 {} · {}/{}",
        g.group_id,
        page + 1,
        tiles.len()
    );
    let mut subject=subjects(json!({"views":[{"subject":"assembly","intent":intent,
        "focus":[{"occurrence":g.hosts[0]}],"context":g.hosts[1..],"viewDirection":g.view_direction,
        "size":{"width":SIDE,"height":SIDE},"framing":{"target":tile.target,"distance":tile.height_mm/0.8}}]}))?.remove(0);
    subject.role = Some(Role::Fastening);
    subject.title = Some(intent);
    let mut view = renderer.render(&subject.request)?;
    let ViewSource::Cad { recipe } = &view.view.source else {
        return Err(RenderError::Protocol("缺少编号图相机".into()));
    };
    let mut labels = Vec::new();
    let mut steps = Vec::new();
    for s in &tile.steps {
        let pixel = sop_render::projected_pixel(&recipe.camera, recipe.resolution, s.point)
            .ok_or_else(|| {
                RenderError::Invalid("编号点位超出实际画面，不能生成完整编号图".into())
            })?;
        labels.push((s.number, pixel));
        let mut step = json!({"number":s.number,"occurrence":s.occurrence,"point":s.point,"radiusMm":s.radius,"pixel":pixel});
        if let Strategy::CrossBalanced = strategy {
            step["band"] = json!(s.band);
            step["oppositePrevious"] = json!(s.opposite_previous);
        }
        steps.push(step);
    }
    view.png = sop_render::number_axes_png(&view.png, &labels)?;
    let (mut meta, mut artifact, png) = subject.artifact(renderer, origin, view)?;
    let note = format!(
        "{name}草稿：以本组孔心投影包围框中心为基准，{rule}图页按区域拆分，跨图按全局编号读。仅表示轴线投影，不确认遮挡、可达性、阶段、力矩、受力均衡或工艺合规性。"
    );
    artifact.warnings.push(note.clone());
    artifact.sources.push(Source {
        kind: sop_model::SourceKind::Cad,
        reference: format!("装配组 {} · {name} · 第 {} 页", g.group_id, page + 1),
        note: Some(inspection_id.into()),
    });
    artifact.sources.extend(tile.steps.iter().map(|s| Source {
        kind: sop_model::SourceKind::Cad,
        reference: format!("#{} · 实例 {}", s.number, s.occurrence),
        note: Some(origin.sha256.to_owned()),
    }));
    meta["role"] = json!("tightening");
    result["previewOnly"] = json!(true);
    result["inspectionId"] = json!(inspection_id);
    result["groupId"] = json!(g.group_id);
    result["status"] = json!("draft");
    result["target"] = json!(g.hosts[0]);
    result["viewDirection"] = json!(g.view_direction);
    result["page"] = json!(page);
    result["next"] = json!((page + 1 < tiles.len()).then_some(page + 1));
    result["steps"] = Value::Array(steps);
    result["groupWarnings"] = row["warnings"].clone();
    result["routeNote"] = Value::String(note);
    result["views"] = Value::Array(vec![meta]);
    if result.to_string().len() > PAGE_BYTES {
        return Err(RenderError::Invalid(
            "编号图实例明细超出单次返回上限".into(),
        ));
    }
    Ok((result, artifact, png))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(points: &[[f64; 3]]) -> Value {
        json!({
            "groupId": 0, "basis": "headSide", "hosts": ["9"], "viewDirection": [0., 0., 1.],
            "pointCount": points.len(), "points": points,
            "pointOccurrences": (1..=points.len()).map(|n| n.to_string()).collect::<Vec<_>>(),
        })
    }

    #[test]
    fn projected_ties_and_split_pages_keep_their_global_order() -> Result<(), RenderError> {
        let mut g = group(&[[0., 0., 0.], [0., 15., -64.], [0., 5., 0.], [0., 20., 0.]]);
        let route = plan(&g, Strategy::default())?;
        assert_eq!(route.summary["strategy"], "centerOut");
        assert_eq!(route.tiles[0].steps[0].occurrence, "2");
        g["points"][0][1] = json!(-300.);
        let tiles = plan(&g, Strategy::CenterOut)?.tiles;
        assert!(tiles.len() > 1);
        let mut all = tiles.into_iter().flat_map(|t| t.steps).collect::<Vec<_>>();
        all.sort_by_key(|s| s.number);
        let result = all
            .iter()
            .map(|s| (s.number, s.occurrence.as_str(), s.point[1]))
            .collect::<Vec<_>>();
        assert_eq!(
            result,
            [(1, "3", 5.), (2, "2", 15.), (3, "1", -300.), (4, "4", 20.)]
        );
        g["points"][3][1] = json!(15.);
        assert!(plan(&g, Strategy::CenterOut).is_err());
        Ok(())
    }

    #[test]
    fn cross_keeps_ties_and_carries_direction_between_bands() -> Result<(), RenderError> {
        let g = group(&[
            [0., 0., 0.],
            [10., 0., 0.],
            [0., 10., 0.],
            [-10., 0., 0.],
            [0., -10., 0.],
            [20., 0., 0.],
            [0., 20., 0.],
            [-20., 0., 0.],
            [0., -20., 0.],
        ]);
        let strategy = Strategy::deserialize(json!("crossBalanced"))
            .map_err(|e| RenderError::Invalid(e.to_string()))?;
        let route = plan(&g, strategy)?;
        let steps = route.tiles[0]
            .steps
            .iter()
            .map(|s| (s.occurrence.as_str(), s.band, s.opposite_previous))
            .collect::<Vec<_>>();
        assert_eq!(
            steps,
            [
                ("1", 1, None),
                ("2", 2, None),
                ("4", 2, Some(true)),
                ("3", 2, Some(false)),
                ("5", 2, Some(true)),
                ("7", 3, Some(true)),
                ("9", 3, Some(true)),
                ("6", 3, Some(false)),
                ("8", 3, Some(true)),
            ]
        );
        assert_eq!(
            summary(&g, strategy)?,
            json!({"strategy":"crossBalanced", "total":9, "center":[0.,0.,0.],
                "pageCount":1, "oppositeCount":5, "bandCount":3})
        );
        Ok(())
    }

    #[test]
    fn cross_limits_radial_backtracking_before_pagination() -> Result<(), RenderError> {
        let g = group(&[
            [10., 0., 0.],
            [0., 10.5, 0.],
            [-11., 0., 0.],
            [-11.2, 0., 0.],
            [-40., 0., 0.],
            [40., 0., 0.],
            [0., -10.5, 0.],
        ]);
        let route = plan(&g, Strategy::CrossBalanced)?;
        assert!(route.tiles.len() > 1);
        assert_eq!(route.summary["oppositeCount"], 4);
        assert_eq!(route.summary["bandCount"], 3);
        let mut steps = route
            .tiles
            .into_iter()
            .flat_map(|t| t.steps)
            .collect::<Vec<_>>();
        steps.sort_by_key(|s| s.number);
        assert_eq!(
            steps
                .iter()
                .map(|s| (s.occurrence.as_str(), s.band))
                .collect::<Vec<_>>(),
            [
                ("1", 1),
                ("3", 1),
                ("2", 1),
                ("7", 1),
                ("4", 2),
                ("6", 3),
                ("5", 3)
            ]
        );
        Ok(())
    }

    #[test]
    fn ninth_equal_radius_point_cannot_jump_into_first_band() -> Result<(), RenderError> {
        let g = group(&[
            [5., 0., 0.],
            [4., 3., 0.],
            [3., 4., 0.],
            [0., 5., 0.],
            [-3., 4., 0.],
            [-4., -3., 0.],
            [0., -5., 0.],
            [3., -4., 0.],
            [-5., 0., 0.],
        ]);
        let route = plan(&g, Strategy::CrossBalanced)?;
        assert_eq!(route.summary["bandCount"], 2);
        let steps = &route.tiles[0].steps;
        assert_eq!(steps[7].band, 1);
        assert_eq!(steps[8].band, 2);
        assert_eq!(steps[8].occurrence, "9");
        Ok(())
    }
}
