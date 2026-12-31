//! 三维预览用到的两项能力：导出当前模型的显示网格，按一条视线拾取装配实例。
//! 显示网格只给界面看，实例身份只认 `view.pick` 在精确 B-Rep 上的结果。

use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use ts_rs::TS;

use super::{Renderer, STEP_TIMEOUT, join};
use crate::RenderError;
use crate::camera::{Vec3, dot, scale};
use crate::session::Link;

const GLB_MAGIC: [u8; 4] = *b"glTF";
/// 整机导出超时会杀掉会话，几十分钟的打开就白费了，所以比单步命令放宽。
const EXPORT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// 一条视线最先命中的装配实例。坐标用 SolidCraft 模型坐标：毫米，Z 轴朝上。
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PickHit {
    /// 装配实例路径，如 `2/16/22`，与新建项目时的实例路径同一套编号。
    pub occurrence: String,
    /// SolidCraft 给出的实例名，形如 `零件名:序号`。
    pub name: Option<String>,
    pub body: Option<String>,
    pub point: [f64; 3],
    pub normal: Option<[f64; 3]>,
    /// 从视线起点到命中点的距离，毫米。
    pub depth: Option<f64>,
}

/// 仅对工具检查保留根实体命中；它没有可用于派生装配顺序的实例路径。
pub struct AccessHit {
    pub occurrence: Option<String>,
    pub point: Vec3,
    pub depth: f64,
}

impl Renderer {
    /// 把当前模型的显示网格导出为 GLB 写到 `out`。先写进会话可写的工作目录，核对文件头后再移过去，
    /// `out` 要么不出现，要么是完整文件。
    pub fn export_glb(&mut self, out: &Path) -> Result<(), RenderError> {
        self.shots += 1;
        let temp = self
            .work_dir
            .join(format!("viewer-{}-{}.glb", std::process::id(), self.shots));
        export(self.session.as_mut(), &temp, out)
    }

    /// 沿一条视线拾取最近的装配实例，未命中返回 `None`。`origin`、`direction` 用 SolidCraft 模型坐标。
    pub fn pick_ray(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> Result<Option<PickHit>, RenderError> {
        pick(self.session.as_mut(), origin, direction)
    }

    /// 只用直属实体确定工具起点，不让子装配的外界移走杆头基准。
    pub fn access_bounds(
        &mut self,
        occurrence: &str,
    ) -> Result<sop_model::CadCandidateBounds, RenderError> {
        let (_, value) = self.placed_occurrence(occurrence)?;
        let bounds = value["bodies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["path"] == value["path"])
            .filter_map(|b| crate::camera::Bounds::from_json(&b["bbox"]))
            .reduce(crate::camera::Bounds::union)
            .ok_or_else(|| RenderError::Invalid("紧固件没有直属实体".into()))?;
        Ok(sop_model::CadCandidateBounds {
            min: bounds.min,
            max: bounds.max,
        })
    }

    /// 同向工具检查线。引擎若跳过实体，保留命中，但不能以空结果排除遮挡。
    pub fn access_rays(
        &mut self,
        origins: &[Vec3],
        direction: Vec3,
    ) -> Result<(Vec<Vec<AccessHit>>, usize), RenderError> {
        let probes = origins
            .iter()
            .map(|&origin| (origin, direction))
            .collect::<Vec<_>>();
        self.interface_rays(&probes)
    }

    pub fn interface_rays(
        &mut self,
        probes: &[(Vec3, Vec3)],
    ) -> Result<(Vec<Vec<AccessHit>>, usize), RenderError> {
        self.cast_rays(probes, None)
    }

    /// 只对列出的场景实体求交，其余实体不参与。
    pub fn body_rays(
        &mut self,
        probes: &[(Vec3, Vec3)],
        bodies: &[&str],
    ) -> Result<(Vec<Vec<AccessHit>>, usize), RenderError> {
        self.cast_rays(probes, Some(bodies))
    }

    fn cast_rays(
        &mut self,
        probes: &[(Vec3, Vec3)],
        bodies: Option<&[&str]>,
    ) -> Result<(Vec<Vec<AccessHit>>, usize), RenderError> {
        if !(1..=1024).contains(&probes.len())
            || probes.iter().any(|(o, d)| {
                !o.iter().chain(d).all(|v| v.is_finite()) || (dot(*d, *d) - 1.).abs() > 1e-6
            })
        {
            return Err(RenderError::Invalid("检查线数量或方向无效".into()));
        }
        let rays = probes
            .iter()
            .map(|(origin, direction)| json!({"origin":origin,"dir":direction}))
            .collect::<Vec<_>>();
        let mut params = json!({"rays":rays,"all":true});
        if let Some(bodies) = bodies {
            params["bodies"] = json!(bodies);
        }
        let result = self
            .session
            .command("view.pick", params, super::INSPECTION_TIMEOUT)?;
        let warnings = match result.get("warnings") {
            None | Some(Value::Null) => 0,
            Some(Value::Array(rows)) => rows.len(),
            _ => return Err(RenderError::Protocol("射线警告格式无效".into())),
        };
        let entries = hits_with_paths(self.session.as_mut(), result, probes.len())?;
        let mut batches = Vec::with_capacity(entries.len());
        for (&(origin, direction), entry) in probes.iter().zip(&entries) {
            let mut batch = Vec::new();
            for item in hits(entry)? {
                let occurrence = if item["occurrence"].is_null()
                    || item["occurrence"].as_array().is_some_and(Vec::is_empty)
                {
                    None
                } else {
                    Some(hit(item)?.occurrence)
                };
                let point = vec3(item.get("point"))
                    .ok_or_else(|| RenderError::Protocol("工具射线缺少命中坐标".into()))?;
                let offset = [0, 1, 2].map(|i| point[i] - origin[i]);
                let depth = dot(offset, direction);
                if !depth.is_finite()
                    || depth < 0.
                    || (0..3).any(|i| (offset[i] - depth * direction[i]).abs() > 0.001)
                    || item["depth"]
                        .as_f64()
                        .is_some_and(|d| (d - depth).abs() > 0.001)
                {
                    return Err(RenderError::Protocol(
                        "工具射线命中不在所查方向或深度不符".into(),
                    ));
                }
                batch.push(AccessHit {
                    occurrence,
                    point,
                    depth,
                });
            }
            batches.push(batch);
        }
        Ok((batches, warnings))
    }

    /// 沿视线找到 `occurrence`（完整实例路径，含其下级）的第一处精确命中，同时给出挡在前面的实例。
    pub fn pick_ray_through(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
        occurrence: &str,
    ) -> Result<(Option<PickHit>, Vec<String>), RenderError> {
        pick_through(self.session.as_mut(), origin, direction, occurrence)
    }

    /// 不给视线时对准 `occurrence`：从包围盒外沿六个坐标方向穿过它的包围盒中心，再穿过质心，
    /// 返回第一条命中它（含下级）的视线；都没命中为 `None`。
    pub fn aim_at(&mut self, occurrence: &str) -> Result<Option<Aimed>, RenderError> {
        let target = super::canonical_occurrence_path(occurrence)?;
        let (bounds, value) = self.placed_occurrence(&target)?;
        let (min, max) = (bounds.min, bounds.max);
        let mut centers = vec![[0, 1, 2].map(|i| (min[i] + max[i]) / 2.0)];
        centers.extend(vec3(value.pointer("/total/center_of_mass")));
        let reach = [0, 1, 2]
            .map(|i| max[i] - min[i])
            .iter()
            .map(|d| d * d)
            .sum::<f64>()
            .sqrt()
            + 1.0;
        aim(self.session.as_mut(), &centers, reach, &target)
    }
}

/// Studio 对准实例时用的视线和结果。`hit.occurrence` 可能是请求实例的下级。
#[derive(Debug, PartialEq)]
pub struct Aimed {
    pub origin: Vec3,
    pub direction: Vec3,
    pub hit: PickHit,
    pub blocked_by: Vec<String>,
}

const AXES: [Vec3; 6] = [
    [0.0, 0.0, -1.0],
    [0.0, 0.0, 1.0],
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
];

/// 起点退到中心外 `reach`（不小于包围盒对角线），视线必然从实例包围盒外进入。细长件的包围盒
/// 中心在实体内；管、环的中心在孔里，靠垂直于轴的视线命中。所有视线合成一次 `view.pick`。
fn aim(
    mcp: &mut dyn Link,
    centers: &[Vec3],
    reach: f64,
    occurrence: &str,
) -> Result<Option<Aimed>, RenderError> {
    let rays: Vec<(Vec3, Vec3)> = centers
        .iter()
        .flat_map(|center| {
            AXES.map(|direction| {
                let origin = [0, 1, 2].map(|i| center[i] - direction[i] * reach);
                (origin, direction)
            })
        })
        .collect();
    let request: Vec<Value> = rays
        .iter()
        .map(|(origin, dir)| json!({ "origin": origin, "dir": dir }))
        .collect();
    let value = mcp.command(
        "view.pick",
        json!({ "rays": request, "all": true }),
        STEP_TIMEOUT,
    )?;
    let entries = verified_hits(mcp, value, rays.len())?;
    for ((origin, direction), entry) in rays.into_iter().zip(&entries) {
        if let (Some(hit), blocked_by) = through(entry, occurrence)? {
            return Ok(Some(Aimed {
                origin,
                direction,
                hit,
                blocked_by,
            }));
        }
    }
    Ok(None)
}

fn export(mcp: &mut dyn Link, temp: &Path, out: &Path) -> Result<(), RenderError> {
    let temp_text = temp
        .to_str()
        .ok_or_else(|| RenderError::Invalid("工作目录含有无法识别的字符".to_owned()))?;
    let result = mcp
        .tool(
            "export",
            json!({ "path": temp_text, "format": "glb" }),
            EXPORT_TIMEOUT,
        )
        .and_then(|_| {
            let mut head = [0u8; 4];
            fs::File::open(temp)?.read_exact(&mut head)?;
            if head != GLB_MAGIC {
                return Err(RenderError::Protocol("导出的文件不是 GLB".to_owned()));
            }
            Ok(fs::rename(temp, out)?)
        });
    if result.is_err() {
        // 导出失败时工作目录里可能留下半个文件；它本来就可能不存在。
        let _ = fs::remove_file(temp);
    }
    result
}

fn pick(mcp: &mut dyn Link, origin: Vec3, direction: Vec3) -> Result<Option<PickHit>, RenderError> {
    let entry = ray_hits(mcp, origin, direction)?;
    hits(&entry)?.first().map(hit).transpose()
}

/// 沿视线找到 `occurrence`（含其下级）的第一处命中，以及它前面挡着的实例，按远近不重复。
/// 整机里内部零件常被外壳挡住，只取最近命中拿不到它的实体。
fn pick_through(
    mcp: &mut dyn Link,
    origin: Vec3,
    direction: Vec3,
    occurrence: &str,
) -> Result<(Option<PickHit>, Vec<String>), RenderError> {
    through(&ray_hits(mcp, origin, direction)?, occurrence)
}

fn through(entry: &Value, occurrence: &str) -> Result<(Option<PickHit>, Vec<String>), RenderError> {
    let mut blocked_by: Vec<String> = Vec::new();
    for item in hits(entry)? {
        let hit = hit(item)?;
        let inside = hit
            .occurrence
            .strip_prefix(occurrence)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        if inside {
            return Ok((Some(hit), blocked_by));
        }
        if !blocked_by.contains(&hit.occurrence) {
            blocked_by.push(hit.occurrence);
        }
    }
    Ok((None, blocked_by))
}

fn ray_hits(mcp: &mut dyn Link, origin: Vec3, direction: Vec3) -> Result<Value, RenderError> {
    let length = dot(direction, direction).sqrt();
    if !(length.is_finite() && length > 0.0) || origin.iter().any(|v| !v.is_finite()) {
        return Err(RenderError::Invalid("视线无效".to_owned()));
    }
    let dir = scale(direction, 1.0 / length);
    let value = mcp.command(
        "view.pick",
        json!({ "rays": [{ "origin": origin, "dir": dir }], "all": true }),
        STEP_TIMEOUT,
    )?;
    verified_hits(mcp, value, 1)?
        .pop()
        .ok_or_else(|| RenderError::Protocol("view.pick 缺少射线结果".into()))
}

/// 精确求交失败时引擎会跳过实体并返回警告，不能据此断言前方无遮挡。
pub(super) fn verified_hits(
    mcp: &mut dyn Link,
    value: Value,
    count: usize,
) -> Result<Vec<Value>, RenderError> {
    match value.get("warnings") {
        None | Some(Value::Null) => {}
        Some(Value::Array(rows)) if rows.is_empty() => {}
        Some(Value::Array(rows)) => {
            return Err(RenderError::Invalid(format!(
                "{} 项射线求交失败，无法核实可见性",
                rows.len()
            )));
        }
        _ => return Err(RenderError::Protocol("射线警告格式无效".into())),
    }
    hits_with_paths(mcp, value, count)
}

fn hits_with_paths(
    mcp: &mut dyn Link,
    mut value: Value,
    count: usize,
) -> Result<Vec<Value>, RenderError> {
    let Some(Value::Array(mut entries)) = value.get_mut("hits").map(Value::take) else {
        return Err(RenderError::Protocol("view.pick 缺少射线结果".into()));
    };
    if entries.len() != count {
        return Err(RenderError::Protocol(
            "view.pick 返回的命中数与射线数不符".into(),
        ));
    }
    let mut paths = None;
    for entry in &mut entries {
        if let Value::Array(items) = entry {
            for item in items {
                if item["occurrence"].is_null()
                    && (item["section_cap"] == true || item["body"].is_string())
                {
                    let body = item["body"]
                        .as_str()
                        .ok_or_else(|| RenderError::Protocol("命中结果缺少实体名".into()))?;
                    let by_name = match &paths {
                        Some(index) => index,
                        None => paths.insert(super::scene::placed_paths(mcp)?),
                    };
                    let path = by_name
                        .get(body)
                        .ok_or_else(|| RenderError::Protocol("命中结果缺少实体清单记录".into()))?;
                    item["occurrence"] = if path.is_empty() {
                        json!([])
                    } else {
                        json!(super::parse_path(path)?)
                    };
                }
            }
        }
    }
    Ok(entries)
}

/// `all: true` 时一条射线的命中按远近排列；未命中是 `null` 或空数组。
fn hits(entry: &Value) -> Result<&[Value], RenderError> {
    match entry {
        Value::Null => Ok(&[]),
        Value::Array(items) => Ok(items),
        _ => Err(RenderError::Protocol(
            "view.pick 的命中格式无法识别".to_owned(),
        )),
    }
}

/// 除 `point`、`occurrence` 外，整机上实际返回哪些字段待实测，缺了就留空。
fn hit(item: &Value) -> Result<PickHit, RenderError> {
    let point = vec3(item.get("point"))
        .ok_or_else(|| RenderError::Protocol("view.pick 的命中缺少坐标".to_owned()))?;
    let path = item
        .get("occurrence")
        .and_then(Value::as_array)
        .and_then(|steps| steps.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
        .filter(|path| !path.is_empty())
        .ok_or_else(|| RenderError::Protocol("view.pick 的命中缺少装配实例".to_owned()))?;
    let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
    Ok(PickHit {
        occurrence: join(&path),
        name: text("occurrence_name"),
        body: text("body"),
        point,
        normal: vec3(item.get("normal")),
        depth: item.get("depth").and_then(Value::as_f64),
    })
}

fn vec3(value: Option<&Value>) -> Option<Vec3> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// 记下收到的调用；`export` 时把 `glb` 写到请求的路径。
    struct FakeSession {
        calls: Vec<(String, Value)>,
        reply: Value,
        glb: Option<Vec<u8>>,
    }

    impl FakeSession {
        fn new(reply: Value) -> Self {
            Self {
                calls: Vec::new(),
                reply,
                glb: None,
            }
        }
    }

    impl Link for FakeSession {
        fn tool(
            &mut self,
            name: &str,
            arguments: Value,
            _: Duration,
        ) -> Result<Value, RenderError> {
            if let (Some(bytes), Some(path)) = (&self.glb, arguments["path"].as_str()) {
                fs::write(path, bytes)?;
            }
            self.calls.push((name.to_owned(), arguments));
            Ok(self.reply.clone())
        }

        fn is_broken(&self) -> bool {
            false
        }

        fn mark_broken(&mut self) {}

        fn command(&mut self, id: &str, params: Value, _: Duration) -> Result<Value, RenderError> {
            self.calls.push((id.to_owned(), params));
            Ok(self.reply.clone())
        }
    }

    #[test]
    fn export_moves_checked_glb_into_place() -> TestResult {
        let dir = tempfile::tempdir()?;
        let (temp, out) = (dir.path().join("work.glb"), dir.path().join("model.glb"));
        let mut session = FakeSession::new(json!({}));
        session.glb = Some(b"glTF\x02\0\0\0payload".to_vec());
        export(&mut session, &temp, &out)?;
        assert_eq!(fs::read(&out)?, b"glTF\x02\0\0\0payload");
        assert!(!temp.exists());
        assert_eq!(session.calls.len(), 1);
        let (name, arguments) = &session.calls[0];
        assert_eq!(name, "export");
        assert_eq!(arguments["format"], "glb");
        assert_eq!(arguments["path"].as_str(), temp.to_str());
        Ok(())
    }

    #[test]
    fn export_rejects_other_files_and_leaves_nothing() -> TestResult {
        let dir = tempfile::tempdir()?;
        let (temp, out) = (dir.path().join("work.glb"), dir.path().join("model.glb"));
        let mut session = FakeSession::new(json!({}));
        session.glb = Some(b"PK\x03\x04".to_vec());
        let result = export(&mut session, &temp, &out);
        assert!(matches!(result, Err(RenderError::Protocol(_))));
        assert!(!temp.exists() && !out.exists());

        session.glb = None;
        let result = export(&mut session, &temp, &out);
        assert!(matches!(result, Err(RenderError::Io(_))), "没写出文件");
        assert!(!out.exists());
        Ok(())
    }

    #[test]
    fn incomplete_picks_never_certify_visibility_and_caps_use_the_world_name() -> TestResult {
        let mut session = FakeSession::new(json!({"version":"sc/v1","units":"mm","warnings":[],
            "leaves":[{"world_name":"placed","definition_name":"Base","path_ids":["7","2"]}]}));
        assert!(
            verified_hits(
                &mut session,
                json!({"warnings":["unknown body"],"hits":[[]]}),
                1
            )
            .is_err()
        );
        assert!(session.calls.is_empty());
        let cap = json!({"body":"placed","section_cap":true,"point":[0,0,0]});
        let hit = json!({"body":"placed","point":[1,1,0]});
        let hits = verified_hits(&mut session, json!({"hits":[[cap],[hit]]}), 2)?;
        assert_eq!(hits[0][0]["occurrence"], json!([7, 2]));
        assert_eq!(hits[1][0]["occurrence"], json!([7, 2]));
        assert_eq!(session.calls.len(), 1);
        assert_eq!(session.calls[0].0, "sop.manifest");
        Ok(())
    }

    #[test]
    fn access_checks_recover_unindexed_placements_but_keep_root_bodies_unmapped() -> TestResult {
        let reply = json!({
            "hits": [[
                {"body":"placed","point":[0,0,1]},
                {"body":"root","point":[0,0,2]}
            ]],
            "version":"sc/v1", "units":"mm", "warnings":[],
            "leaves":[
                {"world_name":"placed","definition_name":"Pin","path_ids":["7","10001"]},
                {"world_name":"root","definition_name":"Plate","path_ids":[]}
            ]
        });
        let mut renderer = Renderer {
            session: Box::new(FakeSession::new(reply)),
            version: String::new(),
            work_dir: Default::default(),
            shots: 0,
        };
        let (batches, warnings) = renderer.access_rays(&[[0.; 3]], [0., 0., 1.])?;
        assert_eq!(warnings, 0);
        assert_eq!(batches[0][0].occurrence.as_deref(), Some("7/10001"));
        assert_eq!(batches[0][1].occurrence, None);
        Ok(())
    }

    #[test]
    fn pick_returns_nearest_instance() -> TestResult {
        let mut session = FakeSession::new(json!({ "hits": [[
            { "point": [1.0, 2.0, 44.8], "normal": [0, 0, 1], "depth": 211.8,
              "occurrence": [2, 16, 22], "occurrence_name": "壳体:1", "body": "壳体" },
            { "point": [1.0, 2.0, 17.15], "occurrence": [2, 4] }
        ]] }));
        let hit = pick(&mut session, [0.0, 0.0, 300.0], [0.0, 0.0, -2.0])?;
        assert_eq!(
            hit,
            Some(PickHit {
                occurrence: "2/16/22".to_owned(),
                name: Some("壳体:1".to_owned()),
                body: Some("壳体".to_owned()),
                point: [1.0, 2.0, 44.8],
                normal: Some([0.0, 0.0, 1.0]),
                depth: Some(211.8),
            })
        );
        let (id, params) = &session.calls[0];
        assert_eq!(id, "view.pick");
        assert_eq!(
            params,
            &json!({ "rays": [{ "origin": [0.0, 0.0, 300.0], "dir": [0.0, 0.0, -1.0] }], "all": true })
        );
        Ok(())
    }

    #[test]
    fn pick_through_reaches_an_occluded_instance_and_names_what_blocks_it() -> TestResult {
        let reply = json!({ "hits": [[
            { "point": [0.0, 0.0, 50.0], "occurrence": [2, 16], "body": "盖板" },
            { "point": [0.0, 0.0, 49.0], "occurrence": [2, 16], "body": "盖板" },
            { "point": [0.0, 0.0, 30.0], "occurrence": [2, 40], "body": "腔体" },
            { "point": [0.0, 0.0, 20.0], "occurrence": [2, 160, 3], "body": "杆" },
            { "point": [0.0, 0.0, 10.0], "occurrence": [2, 41] }
        ]] });
        let mut session = FakeSession::new(reply.clone());
        let (hit, blocked) =
            pick_through(&mut session, [0.0, 0.0, 300.0], [0.0, 0.0, -1.0], "2/160")?;
        assert_eq!(
            hit.map(|h| (h.occurrence, h.body)),
            Some(("2/160/3".to_owned(), Some("杆".to_owned())))
        );
        assert_eq!(blocked, ["2/16", "2/40"]);
        // 同前缀的兄弟实例不算在内。
        let mut session = FakeSession::new(reply);
        let (hit, blocked) =
            pick_through(&mut session, [0.0, 0.0, 300.0], [0.0, 0.0, -1.0], "2/4")?;
        assert_eq!(hit, None);
        assert_eq!(blocked, ["2/16", "2/40", "2/160/3", "2/41"]);
        Ok(())
    }

    #[test]
    fn aim_sends_every_ray_at_once_and_keeps_the_first_that_reaches_the_instance() -> TestResult {
        let blocker = json!({ "point": [5.0, 5.0, 12.0], "occurrence": [2, 40] });
        let rod = json!({ "point": [5.0, 5.0, 6.0], "occurrence": [2, 160, 3], "body": "杆" });
        let mut entries = vec![json!([blocker]), json!([blocker, rod]), json!(null)];
        entries.resize(6, json!([]));
        let mut session = FakeSession::new(json!({ "hits": entries }));
        let aimed = aim(&mut session, &[[5.0, 5.0, 5.0]], 20.0, "2/160")?.ok_or("对准")?;
        assert_eq!(aimed.hit.occurrence, "2/160/3");
        assert_eq!(aimed.hit.body.as_deref(), Some("杆"));
        assert_eq!(aimed.origin, [5.0, 5.0, -15.0]);
        assert_eq!(aimed.direction, [0.0, 0.0, 1.0]);
        assert_eq!(aimed.blocked_by, ["2/40"]);
        assert_eq!(session.calls.len(), 1);
        let rays = &session.calls[0].1["rays"];
        assert_eq!(rays.as_array().map(Vec::len), Some(6));
        assert_eq!(
            rays[0],
            json!({ "origin": [5.0, 5.0, 25.0], "dir": [0.0, 0.0, -1.0] })
        );

        let mut session = FakeSession::new(json!({ "hits": vec![json!([blocker]); 12] }));
        assert_eq!(
            aim(&mut session, &[[5.0; 3], [6.0; 3]], 20.0, "2/160")?,
            None
        );
        assert_eq!(
            session.calls[0].1["rays"].as_array().map(Vec::len),
            Some(12)
        );

        let mut session = FakeSession::new(json!({ "hits": [[]] }));
        assert!(matches!(
            aim(&mut session, &[[5.0; 3]], 20.0, "2/160"),
            Err(RenderError::Protocol(_))
        ));
        Ok(())
    }

    #[test]
    fn pick_miss_is_none() -> TestResult {
        for hits in [json!([null]), json!([[]])] {
            let mut session = FakeSession::new(json!({ "hits": hits }));
            assert_eq!(pick(&mut session, [0.0; 3], [1.0, 0.0, 0.0])?, None);
        }
        Ok(())
    }

    #[test]
    fn pick_rejects_bad_rays_and_replies() {
        let mut session = FakeSession::new(json!({ "hits": [] }));
        assert!(matches!(
            pick(&mut session, [0.0; 3], [0.0; 3]),
            Err(RenderError::Invalid(_))
        ));
        assert!(session.calls.is_empty(), "无效视线不发给 SolidCraft");
        assert!(matches!(
            pick(&mut session, [0.0; 3], [1.0, 0.0, 0.0]),
            Err(RenderError::Protocol(_))
        ));
        let mut session = FakeSession::new(json!({ "hits": [[{ "point": [0, 0, 0] }]] }));
        assert!(matches!(
            pick(&mut session, [0.0; 3], [1.0, 0.0, 0.0]),
            Err(RenderError::Protocol(_))
        ));
    }
}
