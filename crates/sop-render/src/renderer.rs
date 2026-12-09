//! 一个已打开模型的 SolidCraft 会话，按出图要求截图并定位标注。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use sop_model::{
    Anchor3d, CadRecipe, FieldRef, Finding, LengthUnit, Rect, Selector, SelectorRole, Severity,
    Side, Source, SourceKind, View, ViewPurpose, ViewSource,
};

use crate::camera::{Bounds, Orbit, Vec3, add, dot, scale, sub};
use crate::plan::{self, Mark};
use crate::session::Session;
use crate::{FocusTarget, RenderError, RenderedView, ViewRequest};

const INIT_TIMEOUT: Duration = Duration::from_secs(60);
/// 冷读大装配实测接近 36 分钟，留足余量。
const OPEN_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
const STEP_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// 白模基底色（用于背景参照件/腔体与白模细节图），高对比浅灰白，呈现干净工程白模质感。
const WHITE_MODEL: &str = "#ECEFF3";
/// 焦点件调色板：同类零件同色，多类零件自动区分颜色，便于工位按图号辨认。
const FOCUS_PALETTE: &[&str] = &[
    "#E8590C", "#D97706", "#16A34A", "#2563EB", "#9333EA", "#DC2626",
];
/// 局部视图的默认视角：偏高俯角便于看清腔内安装位。
const DEFAULT_YAW: f64 = 0.52;
const DEFAULT_PITCH: f64 = 0.78;
/// 局部装配视图填充比例：模型占满大部分画面，同时保留引线与标注边距。
const FILL_LOCAL: f64 = 0.76;
/// 放大细节白模填充比例：单个零件/组件/预制件放大特写。
const FILL_DETAIL: f64 = 0.84;

/// 96 dpi 下一个像素对应的 EMU；出图按两倍分辨率。
const EMU_PER_PIXEL: f64 = 9525.0;
const PIXEL_DENSITY: f64 = 2.0;
const MAX_SIDE: f64 = 4096.0;
const MIN_SIDE: f64 = 16.0;

/// 每个焦点件发出的拾取射线数：中心加八个方向各三圈。
const RAYS_PER_FOCUS: usize = 25;
const MAX_RAYS: usize = 1024;
const RING: [f64; 3] = [0.35, 0.7, 0.92];
const DIRECTIONS: [[f64; 2]; 8] = [
    [1.0, 0.0],
    [-1.0, 0.0],
    [0.0, 1.0],
    [0.0, -1.0],
    [1.0, 1.0],
    [1.0, -1.0],
    [-1.0, 1.0],
    [-1.0, -1.0],
];

/// 持有一个已打开模型的 SolidCraft 子进程。
pub struct Renderer {
    session: Session,
    version: String,
    work_dir: PathBuf,
}

/// 装配实例的名称和包围盒。
#[derive(Clone)]
struct Part {
    path: Vec<u64>,
    name: String,
    bounds: Bounds,
    definitions: Vec<PlacedDefinition>,
}

#[derive(Clone)]
struct PlacedDefinition {
    id: u64,
    path: Vec<u64>,
}

impl PlacedDefinition {
    fn from_body(body: &Value) -> Option<Self> {
        Some(Self {
            id: body.get("component")?.as_u64()?,
            path: body
                .get("path")?
                .as_array()?
                .iter()
                .map(Value::as_u64)
                .collect::<Option<_>>()?,
        })
    }
}

/// 出图时对模型显示状态做过的改动，出图后据此恢复。
#[derive(Default)]
struct Changes {
    isolated: bool,
    hidden: Vec<Vec<u64>>,
    colored: Vec<String>,
}

struct Shot {
    orbit: Orbit,
    png: Vec<u8>,
    /// 每个焦点件第一条落在自身可见表面上的拾取结果。
    hits: Vec<Option<Hit>>,
    shared_appearance: bool,
    alternate_side: bool,
    size: [u32; 2],
}

#[derive(Clone)]
struct Hit {
    point: Vec3,
    path: Vec<u64>,
}

struct Paths {
    focus: Vec<Vec<u64>>,
    context: Vec<Vec<u64>>,
    hidden: Vec<Vec<u64>>,
}

impl Renderer {
    /// 启动 SolidCraft 并打开模型。大装配首次打开可能需要几十分钟。
    pub fn open(exe: &Path, step: &Path, work_dir: &Path) -> Result<Self, RenderError> {
        let step = std::path::absolute(step)?;
        let work_dir = std::path::absolute(work_dir)?;
        fs::create_dir_all(&work_dir)?;
        let model_dir = step
            .parent()
            .ok_or_else(|| RenderError::Invalid("模型路径没有所在目录".to_owned()))?;
        let step_text = step
            .to_str()
            .ok_or_else(|| RenderError::Invalid("模型路径含有无法识别的字符".to_owned()))?;

        let mut session = Session::spawn(exe, &[model_dir, work_dir.as_path()])?;
        session.initialize(INIT_TIMEOUT)?;
        let version = session
            .tool("version", json!({}), INIT_TIMEOUT)?
            .get("version")
            .and_then(Value::as_str)
            .ok_or_else(|| RenderError::Protocol("version 没有返回版本号".to_owned()))?
            .to_owned();
        session.tool("open", json!({ "path": step_text }), OPEN_TIMEOUT)?;
        Ok(Self {
            session,
            version,
            work_dir,
        })
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// 会话因超时或显示状态无法恢复而中断，需要重新打开模型。
    pub fn is_broken(&self) -> bool {
        self.session.is_broken()
    }

    /// 按要求出一张图。模型的显示状态在返回前恢复；恢复失败时会话标记为中断。
    pub fn render(&mut self, request: &ViewRequest) -> Result<RenderedView, RenderError> {
        self.render_with_direction(request, false)
    }

    /// 正反双图的每个图位仍可调整取景，但必须保留其请求的观察侧。
    pub fn render_on_requested_side(
        &mut self,
        request: &ViewRequest,
    ) -> Result<RenderedView, RenderError> {
        self.render_with_direction(request, true)
    }

    fn render_with_direction(
        &mut self,
        request: &ViewRequest,
        requested_side_only: bool,
    ) -> Result<RenderedView, RenderError> {
        if self.session.is_broken() {
            return Err(RenderError::Broken);
        }
        let paths = validate(request)?;
        let focus = paths
            .focus
            .iter()
            .map(|path| self.part(path))
            .collect::<Result<Vec<_>, _>>()?;
        let context = paths
            .context
            .iter()
            .map(|path| self.part(path))
            .collect::<Result<Vec<_>, _>>()?;

        let mut changes = Changes::default();
        let staged = self.stage(
            request,
            &paths,
            &focus,
            &context,
            &mut changes,
            requested_side_only,
        );
        let shot = match (staged, self.restore(&changes)) {
            (Ok(shot), Ok(())) => shot,
            (Err(error), Ok(())) => return Err(error),
            (staged, Err(restore)) => {
                self.session.mark_broken();
                return Err(staged.err().unwrap_or(restore));
            }
        };
        Ok(self.assemble(request, &paths, &focus, shot))
    }

    fn part(&mut self, path: &[u64]) -> Result<Part, RenderError> {
        let last = path.last().copied().unwrap_or_default();
        let value = self.session.command(
            "occurrence.properties",
            json!({ "occurrence": last, "path": path }),
            STEP_TIMEOUT,
        )?;
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RenderError::Protocol("装配实例属性缺少名称".to_owned()))?
            .to_owned();
        Ok(Part {
            path: path.to_vec(),
            name,
            bounds: Bounds::from_properties(&value)?,
            definitions: value
                .get("bodies")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(PlacedDefinition::from_body)
                .collect(),
        })
    }

    /// 调整显示、截图并拾取。所做改动先记入 changes，无论成败都由调用方恢复。
    fn stage(
        &mut self,
        request: &ViewRequest,
        paths: &Paths,
        focus: &[Part],
        context: &[Part],
        changes: &mut Changes,
        requested_side_only: bool,
    ) -> Result<Shot, RenderError> {
        let size = image_size(request.rect);
        let isolate = request.purpose != ViewPurpose::Overview;
        let shown: Vec<Vec<u64>> = paths.focus.iter().chain(&paths.context).cloned().collect();
        if isolate {
            changes.isolated = true;
            self.visibility(json!({ "visible": true, "isolate": true, "paths": shown }))?;
        }
        if !paths.hidden.is_empty() {
            changes.hidden.clone_from(&paths.hidden);
            self.visibility(json!({ "visible": false, "paths": paths.hidden }))?;
        }
        let reference_definitions = definitions_by_id(context, &paths.hidden);
        // 颜色写到组件定义。只对有不同实例共用定义的焦点停用高亮。
        let neutral_focus: BTreeSet<&str> = focus
            .iter()
            .filter(|part| {
                part.visible_definitions(&paths.hidden)
                    .any(|body| different_placement_of(body, &reference_definitions))
            })
            .map(|part| part.name.as_str())
            .collect();
        let mut context_components: Vec<String> = context
            .iter()
            .map(|part| part.name.clone())
            .chain(neutral_focus.iter().map(|name| (*name).to_owned()))
            .collect();
        context_components.sort();
        context_components.dedup();
        if !context_components.is_empty() {
            changes.colored.extend(context_components.iter().cloned());
            self.session.command(
                "appearance.assign",
                json!({
                    "components": context_components,
                    "color": WHITE_MODEL,
                    "pbr": { "metallic": 0.04, "roughness": 0.78, "dielectric_ior": 1.45 }
                }),
                STEP_TIMEOUT,
            )?;
        }

        let mut focus_groups: Vec<(String, Vec<String>)> = Vec::new();
        for part in focus {
            let key = display_name(&part.name).to_owned();
            if let Some((_, list)) = focus_groups.iter_mut().find(|(k, _)| k == &key) {
                if !list.contains(&part.name) {
                    list.push(part.name.clone());
                }
            } else {
                focus_groups.push((key, vec![part.name.clone()]));
            }
        }
        let is_detail = request.purpose == ViewPurpose::Foolproof
            || (request.purpose == ViewPurpose::LocalAssembly && context.is_empty());
        let pure_white_detail = is_detail && context.is_empty() && focus_groups.len() == 1;
        for (idx, (_, mut components)) in focus_groups.into_iter().enumerate() {
            components.retain(|name| !neutral_focus.contains(name.as_str()));
            if components.is_empty() {
                continue;
            }
            changes.colored.extend(components.iter().cloned());
            let color = if pure_white_detail {
                WHITE_MODEL
            } else {
                FOCUS_PALETTE[idx % FOCUS_PALETTE.len()]
            };
            self.session.command(
                "appearance.assign",
                json!({
                    "components": components,
                    "color": color,
                    "pbr": { "metallic": 0.06, "roughness": 0.65, "dielectric_ior": 1.45 }
                }),
                STEP_TIMEOUT,
            )?;
        }
        changes.colored.sort();
        changes.colored.dedup();

        let aspect = f64::from(size[0]) / f64::from(size[1]);
        let fill = if is_detail { FILL_DETAIL } else { FILL_LOCAL };
        let isolated_bounds = if isolate {
            let framing_parts: Vec<Bounds> = if is_detail {
                // 细节放大图只按焦点件包围盒取景，直接拉近放大到安装局部/预制件。
                focus.iter().map(|part| part.bounds).collect()
            } else {
                focus
                    .iter()
                    .chain(context)
                    .map(|part| part.bounds)
                    .collect()
            };
            Some(
                framing_parts
                    .into_iter()
                    .reduce(Bounds::union)
                    .ok_or_else(|| RenderError::Invalid("局部视图至少需要一个焦点件".to_owned()))?,
            )
        } else {
            None
        };
        let mut orbit = if let Some(bounds) = isolated_bounds {
            Orbit::framing(bounds, DEFAULT_YAW, DEFAULT_PITCH, aspect, fill)
        } else {
            let fit = self.session.command(
                "render.camera.fit",
                json!({ "aspect": aspect }),
                STEP_TIMEOUT,
            )?;
            Orbit::from_fit(&fit)?
        };
        if request.side == Side::Back {
            orbit = orbit.flipped();
        }

        let requested_orbit = orbit;
        let visible_scope = isolate.then_some(&shown[..]);
        let probe = probe_sample(focus, 6);
        let probe_slice = if probe.len() < focus.len() {
            &probe[..]
        } else {
            focus
        };
        let initial_probe = self.pick(orbit, probe_slice, &paths.hidden, visible_scope)?;
        let mut best_hits = initial_probe.iter().filter(|h| h.is_some()).count();
        let mut winning_probe = Some(initial_probe);
        if !probe_slice.is_empty() && best_hits < probe_slice.len() {
            for candidate in fallback_orbits(orbit, isolated_bounds, aspect, fill) {
                if requested_side_only && dot(requested_orbit.forward(), candidate.forward()) <= 0.0
                {
                    continue;
                }
                let candidate_hits =
                    self.pick(candidate, probe_slice, &paths.hidden, visible_scope)?;
                let count = candidate_hits.iter().filter(|h| h.is_some()).count();
                if count > best_hits {
                    orbit = candidate;
                    winning_probe = Some(candidate_hits);
                    best_hits = count;
                    if best_hits == probe_slice.len() {
                        break;
                    }
                }
            }
        }
        let hits = if probe_slice.len() == focus.len() {
            winning_probe.unwrap_or_default()
        } else {
            self.pick(orbit, focus, &paths.hidden, visible_scope)?
        };
        let png = self.screenshot(orbit, size)?;
        Ok(Shot {
            orbit,
            png,
            hits,
            shared_appearance: !neutral_focus.is_empty(),
            alternate_side: dot(requested_orbit.forward(), orbit.forward()) <= 0.0,
            size,
        })
    }

    fn visibility(&mut self, params: Value) -> Result<(), RenderError> {
        self.session
            .command("browser.visibility", params, STEP_TIMEOUT)
            .map(drop)
    }

    fn screenshot(&mut self, orbit: Orbit, size: [u32; 2]) -> Result<Vec<u8>, RenderError> {
        // 旧会话遗留的文件不能被误认为本次截图。
        let scratch = tempfile::Builder::new()
            .prefix("render-")
            .tempdir_in(&self.work_dir)
            .map_err(|_| RenderError::Screenshot("无法创建临时工作目录，请检查本地磁盘后重试"))?;
        let path = scratch.path().join("view.png");
        let path_text = path
            .to_str()
            .ok_or_else(|| RenderError::Invalid("工作目录含有无法识别的字符".to_owned()))?;
        self.session.tool(
            "screenshot",
            json!({
                "camera": orbit.to_json(),
                "width": size[0],
                "height": size[1],
                "path": path_text,
                "grid": false,
                "axes": false,
            }),
            STEP_TIMEOUT,
        )?;
        let png = fs::read(&path).map_err(|error| {
            RenderError::Screenshot(match error.kind() {
                ErrorKind::NotFound => "没有生成图片，请检查 SolidCraft 与本地磁盘后重试",
                _ => "无法读取图片，请检查本地磁盘后重试",
            })
        })?;
        validate_screenshot(&png, size)?;
        Ok(png)
    }

    /// 沿视线向每个焦点件发一束射线，取第一条落在该零件可见表面上的命中。
    fn pick(
        &mut self,
        orbit: Orbit,
        focus: &[Part],
        hidden: &[Vec<u64>],
        shown: Option<&[Vec<u64>]>,
    ) -> Result<Vec<Option<Hit>>, RenderError> {
        if focus.is_empty() {
            return Ok(Vec::new());
        }
        let forward = orbit.forward();
        let (right, up) = (orbit.right(), orbit.up());
        let reach = 10.0 * orbit.distance
            + focus
                .iter()
                .map(|part| part.bounds)
                .reduce(Bounds::union)
                .map_or(0.0, |bounds| bounds.diag());
        let mut rays = Vec::with_capacity(focus.len() * RAYS_PER_FOCUS);
        for part in focus {
            let center = part.bounds.center();
            let (half_width, half_height) = part.bounds.corners().iter().fold(
                (0.0_f64, 0.0_f64),
                |(width, height), &corner| {
                    let offset = sub(corner, center);
                    (
                        width.max(dot(offset, right).abs()),
                        height.max(dot(offset, up).abs()),
                    )
                },
            );
            let mut targets = vec![center];
            for ring in RING {
                for [dx, dy] in DIRECTIONS {
                    let shift = add(
                        scale(right, dx * ring * half_width),
                        scale(up, dy * ring * half_height),
                    );
                    targets.push(add(center, shift));
                }
            }
            rays.extend(targets.into_iter().map(
                |target| json!({ "origin": sub(target, scale(forward, reach)), "dir": forward }),
            ));
        }
        let value = self.session.command(
            "view.pick",
            json!({ "rays": rays, "all": true }),
            STEP_TIMEOUT,
        )?;
        let entries = value
            .get("hits")
            .and_then(Value::as_array)
            .filter(|entries| entries.len() == rays.len())
            .ok_or_else(|| {
                RenderError::Protocol("view.pick 返回的命中数与射线数不符".to_owned())
            })?;

        let mut hits = Vec::with_capacity(focus.len());
        for (part, chunk) in focus.iter().zip(entries.chunks(RAYS_PER_FOCUS)) {
            let mut found = None;
            for entry in chunk {
                let first = first_visible(entry, hidden, shown)?;
                if let Some(hit) = first.filter(|hit| hit.path.starts_with(&part.path)) {
                    found = Some(hit);
                    break;
                }
            }
            hits.push(found);
        }
        Ok(hits)
    }

    /// 尝试恢复全部改动，返回第一个失败。
    fn restore(&mut self, changes: &Changes) -> Result<(), RenderError> {
        let mut results = Vec::new();
        if changes.isolated {
            results.push(self.session.command(
                "browser.visibility",
                json!({ "visible": true, "unisolate": true }),
                STEP_TIMEOUT,
            ));
        }
        if !changes.hidden.is_empty() {
            results.push(self.session.command(
                "browser.visibility",
                json!({ "visible": true, "paths": changes.hidden }),
                STEP_TIMEOUT,
            ));
        }
        if !changes.colored.is_empty() {
            results.push(self.session.command(
                "appearance.assign",
                json!({ "components": changes.colored, "color": null }),
                STEP_TIMEOUT,
            ));
        }
        match results.into_iter().find_map(Result::err) {
            Some(error) => Err(RenderError::Restore(error.to_string())),
            None => Ok(()),
        }
    }

    fn assemble(
        &self,
        request: &ViewRequest,
        paths: &Paths,
        focus: &[Part],
        shot: Shot,
    ) -> RenderedView {
        let size = shot.size;
        let mut anchors = Vec::new();
        let mut verified = Vec::new();
        let mut findings = Vec::new();
        if shot.shared_appearance {
            findings.push(Finding {
                id: format!("render:{}:shared-appearance", request.view_id),
                severity: Severity::Review,
                page_id: None,
                target: FieldRef::Panel {
                    id: request.view_id.clone(),
                },
                message: "焦点与参照复用同一组件，图片以白模展示。请按实例标注核对，或仅指定焦点件重新出图。".to_owned(),
                expected: None,
                actual: None,
                sources: Vec::new(),
            });
        }
        if shot.alternate_side {
            findings.push(Finding {
                id: format!("render:{}:alternate-side", request.view_id),
                severity: Severity::Review,
                page_id: None,
                target: FieldRef::Panel {
                    id: request.view_id.clone(),
                },
                message: "请求方向的焦点件被遮挡，已改从另一侧出图，请核对实际视角。".to_owned(),
                expected: None,
                actual: None,
                sources: Vec::new(),
            });
        }
        let mut marks = Vec::with_capacity(focus.len());
        for (index, (part, text)) in focus
            .iter()
            .zip(callout_labels(focus, &request.focus))
            .enumerate()
        {
            let k = index + 1;
            let id = format!("{}{k}", request.callout_prefix);
            let hit = shot.hits.get(index).cloned().flatten();
            let point = hit
                .as_ref()
                .map_or_else(|| part.bounds.center(), |hit| hit.point);
            if let Some(hit) = &hit {
                let path = join(&hit.path);
                anchors.push(Anchor3d {
                    id: id.clone(),
                    point: hit.point,
                    occurrence_path: Some(path.clone()),
                });
                verified.push(Source {
                    kind: SourceKind::Cad,
                    reference: path,
                    note: Some(format!("SolidCraft {} 视线拾取命中可见表面", self.version)),
                });
            } else {
                findings.push(Finding {
                    id: format!("render:{}:{k}", request.view_id),
                    severity: Severity::Review,
                    page_id: None,
                    target: FieldRef::Callout { id },
                    message: "焦点件被遮挡或未命中，请核对标注位置".to_owned(),
                    expected: None,
                    actual: None,
                    sources: Vec::new(),
                });
            }
            marks.push(Mark {
                k,
                text,
                tip: shot.orbit.project(point, size[0], size[1]),
                anchored: hit.is_some(),
            });
        }
        let layout = plan::layout(
            request.rect,
            size,
            &request.view_id,
            &request.callout_prefix,
            &marks,
        );
        findings.extend(layout.findings);

        let selectors = [
            (&paths.focus, SelectorRole::Focus),
            (&paths.context, SelectorRole::Context),
            (&paths.hidden, SelectorRole::Hidden),
        ]
        .into_iter()
        .flat_map(|(list, role)| {
            list.iter().map(move |path| Selector {
                occurrence_path: join(path),
                role,
            })
        })
        .collect();
        let recipe = CadRecipe {
            selectors,
            camera: shot.orbit.to_model(),
            resolution: size,
            crop: None,
            units: LengthUnit::Millimeter,
            intent: request.intent.clone(),
            side: request.side,
            verified,
        };
        RenderedView {
            view: View {
                id: request.view_id.clone(),
                purpose: request.purpose,
                source: ViewSource::Cad { recipe },
                datum_id: None,
                anchors,
            },
            png: shot.png,
            callouts: layout.callouts,
            findings,
        }
    }
}

impl Part {
    fn visible_definitions<'a>(
        &'a self,
        hidden: &'a [Vec<u64>],
    ) -> impl Iterator<Item = &'a PlacedDefinition> {
        self.definitions
            .iter()
            .filter(move |body| !hidden.iter().any(|prefix| body.path.starts_with(prefix)))
    }
}

fn definitions_by_id<'a>(
    parts: &'a [Part],
    hidden: &'a [Vec<u64>],
) -> BTreeMap<u64, BTreeSet<&'a [u64]>> {
    let mut definitions = BTreeMap::<u64, BTreeSet<&[u64]>>::new();
    for body in parts
        .iter()
        .flat_map(|part| part.visible_definitions(hidden))
    {
        definitions.entry(body.id).or_default().insert(&body.path);
    }
    definitions
}

fn different_placement_of(
    focus: &PlacedDefinition,
    references: &BTreeMap<u64, BTreeSet<&[u64]>>,
) -> bool {
    references
        .get(&focus.id)
        .is_some_and(|paths| paths.len() > 1 || !paths.contains(focus.path.as_slice()))
}

impl ViewRequest {
    /// 不打开模型先检查出图要求，便于在排队前拒绝。
    pub fn check(&self) -> Result<(), RenderError> {
        validate(self).map(|_| ())
    }
}

fn validate(request: &ViewRequest) -> Result<Paths, RenderError> {
    if request.side == Side::Both {
        return Err(RenderError::Invalid("双面请分别出正面和背面".to_owned()));
    }
    if request.purpose != ViewPurpose::Overview && request.focus.is_empty() {
        return Err(RenderError::Invalid(
            "局部视图至少需要一个焦点件".to_owned(),
        ));
    }
    if request.rect.cx <= 0 || request.rect.cy <= 0 {
        return Err(RenderError::Invalid("面板尺寸无效".to_owned()));
    }
    if request.focus.len() * RAYS_PER_FOCUS > MAX_RAYS {
        return Err(RenderError::Invalid(format!(
            "一张图最多标注 {} 个焦点件",
            MAX_RAYS / RAYS_PER_FOCUS
        )));
    }
    Ok(Paths {
        focus: parse_all(
            request
                .focus
                .iter()
                .map(|target| target.occurrence.as_str()),
        )?,
        context: parse_all(request.context.iter().map(String::as_str))?,
        hidden: parse_all(request.hidden.iter().map(String::as_str))?,
    })
}

fn parse_all<'a>(paths: impl Iterator<Item = &'a str>) -> Result<Vec<Vec<u64>>, RenderError> {
    paths.map(parse_path).collect()
}

/// 解析形如「2/6」的装配实例路径。
fn parse_path(text: &str) -> Result<Vec<u64>, RenderError> {
    let invalid = || RenderError::Invalid(format!("装配实例路径无效：{text}"));
    text.trim()
        .split('/')
        .map(|step| step.trim().parse::<u64>().map_err(|_| invalid()))
        .collect()
}

fn join(path: &[u64]) -> String {
    path.iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join("/")
}

fn validate_screenshot(bytes: &[u8], expected: [u32; 2]) -> Result<(), RenderError> {
    let incomplete = |_| RenderError::Screenshot("PNG 图片不完整或无法读取，请重试出图");
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.ignore_checksums(false);
    let header = decoder.read_header_info().map_err(incomplete)?;
    if [header.width, header.height] != expected {
        return Err(RenderError::Screenshot("图片尺寸与请求不一致，请重试出图"));
    }
    let mut reader = decoder.read_info().map_err(incomplete)?;
    while reader.next_row().map_err(incomplete)?.is_some() {}
    reader.finish().map_err(incomplete)
}

/// 面板按 96 dpi 的两倍出图，长边不超过 4096 像素。
fn image_size(rect: Rect) -> [u32; 2] {
    let width = f64::from(rect.cx) / EMU_PER_PIXEL * PIXEL_DENSITY;
    let height = f64::from(rect.cy) / EMU_PER_PIXEL * PIXEL_DENSITY;
    let shrink = (MAX_SIDE / width.max(height)).min(1.0);
    let side = |value: f64| (value * shrink).round().max(MIN_SIDE) as u32;
    [side(width), side(height)]
}

fn callout_labels(focus: &[Part], targets: &[FocusTarget]) -> Vec<String> {
    let selected: Vec<_> = focus
        .iter()
        .zip(targets)
        .map(|(part, target)| {
            let label = target
                .label
                .as_deref()
                .unwrap_or_else(|| display_name(&part.name));
            (part, target.label.is_some(), label)
        })
        .collect();
    let mut counts = BTreeMap::new();
    for (_, _, label) in &selected {
        *counts.entry(*label).or_insert(0_usize) += 1;
    }
    selected
        .into_iter()
        .map(|(part, manual, label)| {
            if !manual && counts.get(label).is_some_and(|&count| count > 1) {
                format!("[{}] {label}", join(&part.path))
            } else {
                label.to_owned()
            }
        })
        .collect()
}

/// 去掉组件名末尾的实例序号，如「密封圈:1」显示为「密封圈」。
fn display_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((base, number))
            if !base.is_empty()
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            base
        }
        _ => name,
    }
}

/// 一条射线由近到远的命中里，第一个在当前显示状态下可见的。
fn first_visible(
    entry: &Value,
    hidden: &[Vec<u64>],
    shown: Option<&[Vec<u64>]>,
) -> Result<Option<Hit>, RenderError> {
    let items = match entry {
        Value::Null => return Ok(None),
        Value::Array(items) => items,
        _ => {
            return Err(RenderError::Protocol(
                "view.pick 的命中格式无法识别".to_owned(),
            ));
        }
    };
    for item in items {
        let point = item
            .get("point")
            .and_then(Value::as_array)
            .and_then(|values| match values.as_slice() {
                [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
                _ => None,
            })
            .ok_or_else(|| RenderError::Protocol("view.pick 的命中缺少坐标".to_owned()))?;
        let path: Vec<u64> = item
            .get("occurrence")
            .and_then(Value::as_array)
            .map(|steps| steps.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default();
        let is_hidden = hidden.iter().any(|prefix| path.starts_with(prefix));
        let outside =
            shown.is_some_and(|shown| !shown.iter().any(|prefix| path.starts_with(prefix)));
        if !is_hidden && !outside {
            return Ok(Some(Hit { point, path }));
        }
    }
    Ok(None)
}

/// 焦点件被遮挡时依次尝试的备选视角：先翻到对面（如腔体开口侧），再试正俯视开口侧，局部视图再补其余方位。
/// 焦点件较多时按等步长抽取代表子集探测视角，再对胜出视角做全量精确 B-Rep 拾取。
fn probe_sample(focus: &[Part], max: usize) -> Vec<Part> {
    if focus.len() <= max || max == 0 {
        return focus.to_vec();
    }
    let last = focus.len() - 1;
    (0..max)
        .map(|i| focus[i * last / (max - 1)].clone())
        .collect()
}

fn fallback_orbits(
    orbit: Orbit,
    isolated_bounds: Option<Bounds>,
    aspect: f64,
    fill: f64,
) -> Vec<Orbit> {
    let mut out = vec![orbit.flipped()];
    if let Some(bounds) = isolated_bounds {
        // 开口侧高俯角（近俯视），减少腔壁遮挡并更贴近工艺图纸视角。
        let flipped_pitch = if orbit.pitch >= 0.0 { -1.25 } else { 1.25 };
        out.push(Orbit::framing(
            bounds,
            orbit.yaw + std::f64::consts::PI,
            flipped_pitch,
            aspect,
            fill,
        ));
        let half_pi = std::f64::consts::FRAC_PI_2;
        for delta in [half_pi, -half_pi] {
            out.push(Orbit::framing(
                bounds,
                orbit.yaw + delta,
                -orbit.pitch,
                aspect,
                fill,
            ));
            out.push(Orbit::framing(
                bounds,
                orbit.yaw + delta,
                orbit.pitch,
                aspect,
                fill,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_requires_complete_png_at_requested_dimensions()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 3, 2);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&[125; 18])?;
        writer.finish()?;

        validate_screenshot(&bytes, [3, 2])?;
        assert!(validate_screenshot(&bytes, [2, 3]).is_err());
        assert!(validate_screenshot(&bytes[..8], [3, 2]).is_err());
        // Removing the final IEND CRC still leaves the decoded pixels intact.
        assert!(validate_screenshot(&bytes[..bytes.len() - 4], [3, 2]).is_err());
        Ok(())
    }

    #[test]
    fn fallback_orbits_try_flipped_side_first() {
        let base = Orbit {
            target: [0.0, 0.0, 0.0],
            yaw: DEFAULT_YAW,
            pitch: DEFAULT_PITCH,
            distance: 100.0,
        };
        let overview = fallback_orbits(base, None, 1.5, FILL_LOCAL);
        assert_eq!(overview.len(), 1);
        assert_eq!(overview[0], base.flipped());

        let bounds = Bounds {
            min: [-10.0, -10.0, -5.0],
            max: [10.0, 10.0, 5.0],
        };
        let local = fallback_orbits(base, Some(bounds), 1.5, FILL_LOCAL);
        assert_eq!(local.len(), 6);
        assert_eq!(local[0], base.flipped());
    }

    #[test]
    fn paths_and_names_are_parsed() {
        assert_eq!(parse_path("2/6").ok(), Some(vec![2, 6]));
        assert!(parse_path("2//6").is_err());
        assert!(parse_path("").is_err());
        assert_eq!(display_name("密封圈:1"), "密封圈");
        assert_eq!(display_name("A:B"), "A:B");
        assert_eq!(display_name(":3"), ":3");
    }

    #[test]
    fn image_size_follows_panel() {
        let rect = Rect {
            x: 0,
            y: 0,
            cx: 7_200_000,
            cy: 5_400_000,
        };
        assert_eq!(image_size(rect), [1512, 1134]);
        let wide = Rect {
            cx: 36_000_000,
            ..rect
        };
        let [width, height] = image_size(wide);
        assert_eq!(width, 4096);
        assert!((16..4096).contains(&height));
    }

    #[test]
    fn hidden_and_isolated_hits_are_skipped() -> Result<(), RenderError> {
        let entry = json!([
            { "point": [0.0, 0.0, 9.0], "occurrence": [2, 3] },
            { "point": [0.0, 0.0, 5.0], "occurrence": [2, 7, 1] },
            { "point": [0.0, 0.0, 1.0], "occurrence": [2, 6] }
        ]);
        let hidden = [vec![2, 3]];
        let shown = [vec![2, 6]];
        let hit = first_visible(&entry, &hidden, Some(&shown))?;
        assert_eq!(hit.map(|hit| hit.path), Some(vec![2, 6]));
        let hit = first_visible(&entry, &hidden, None)?;
        assert_eq!(hit.map(|hit| hit.path), Some(vec![2, 7, 1]));
        assert!(first_visible(&Value::Null, &hidden, None)?.is_none());
        Ok(())
    }

    #[test]
    fn shared_appearance_needs_same_definition_at_another_visible_path() {
        let a = PlacedDefinition {
            id: 3,
            path: vec![2, 4],
        };
        let b = PlacedDefinition {
            id: 3,
            path: vec![2, 5],
        };
        let c = PlacedDefinition {
            id: 6,
            path: vec![2, 6],
        };
        let reference = [Part {
            path: vec![2],
            name: "参照组件".into(),
            bounds: Bounds {
                min: [0.; 3],
                max: [1.; 3],
            },
            definitions: vec![a.clone(), b, c],
        }];
        assert!(different_placement_of(
            &a,
            &definitions_by_id(&reference, &[])
        ));
        let hidden = [vec![2, 5]];
        assert!(!different_placement_of(
            &a,
            &definitions_by_id(&reference, &hidden)
        ));
    }

    #[test]
    fn probe_sample_caps_and_spans_endpoints() -> Result<(), RenderError> {
        let parts: Vec<Part> = (0..20)
            .map(|i| Part {
                path: vec![i],
                name: format!("p{i}"),
                definitions: Vec::new(),
                bounds: Bounds {
                    min: [0.0, 0.0, 0.0],
                    max: [1.0, 1.0, 1.0],
                },
            })
            .collect();
        let sampled = probe_sample(&parts, 6);
        assert_eq!(sampled.len(), 6);
        assert_eq!(sampled.first().map(|part| part.path.clone()), Some(vec![0]));
        assert_eq!(sampled.last().map(|part| part.path.clone()), Some(vec![19]));
        assert_eq!(probe_sample(&parts[..4], 6).len(), 4);
        Ok(())
    }

    #[test]
    fn conflicting_defaults_use_exact_paths_without_rewriting_manual_labels() {
        let fixture = |leaf, name: &str| Part {
            path: vec![2, leaf],
            name: name.into(),
            definitions: Vec::new(),
            bounds: Bounds {
                min: [0.; 3],
                max: [1.; 3],
            },
        };
        let parts = [
            fixture(4, "支架:1"),
            fixture(5, "支架:2"),
            fixture(6, "垫圈:1"),
        ];
        let mut targets: Vec<_> = parts
            .iter()
            .map(|part| FocusTarget {
                occurrence: join(&part.path),
                label: None,
            })
            .collect();
        assert_eq!(
            callout_labels(&parts, &targets),
            ["[2/4] 支架", "[2/5] 支架", "垫圈"]
        );
        targets[0].label = Some("支架".into());
        assert_eq!(
            callout_labels(&parts, &targets),
            ["支架", "[2/5] 支架", "垫圈"]
        );
    }
}
