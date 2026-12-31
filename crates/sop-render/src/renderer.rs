//! 一个已打开模型的 SolidCraft 会话，按出图要求截图并定位标注。

pub(crate) mod bores;
pub(crate) mod marked;
pub(crate) mod scene;
pub(crate) mod viewer;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::{Cursor, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sop_model::{
    Anchor3d, CadCandidateBounds, CadRecipe, Explode, FieldRef, Finding, LengthUnit, Rect,
    RenderStyle, SectionPlane, Selector, SelectorRole, Severity, Side, Source, SourceKind, View,
    ViewPurpose, ViewSource,
};

use crate::camera::{Bounds, Orbit, Vec3, add, dot, norm, scale, sub};
use crate::plan::{self, Mark, panel_finding};
use crate::session::{Link, Session};
use crate::{FocusOcclusion, RenderError, RenderedView, ViewRequest};

const INIT_TIMEOUT: Duration = Duration::from_secs(60);
/// 冷读大装配实测接近 36 分钟，留足余量。
const OPEN_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
const STEP_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// 整机检查在大装配体上容易耗时过长，超时须低于 Rebon 的 30 s HTTP MCP 限时，
/// 以便 Studio 先于客户端断连返回明确提示并释放共享会话锁。
const INSPECTION_TIMEOUT: Duration = Duration::from_secs(24);

/// 白模基底色（用于背景参照件/腔体与白模细节图），高对比浅灰白，呈现干净工程白模质感。
const WHITE_MODEL: &str = "#ECEFF3";
/// 焦点件调色板：同类零件同色，多类零件自动区分颜色，便于工位按图号辨认。
const FOCUS_PALETTE: &[&str] = &[
    "#E8590C", "#D97706", "#16A34A", "#2563EB", "#9333EA", "#DC2626", "#0891B2", "#DB2777",
];
/// 子装配内次要实体的浅色等级：与主件同色系但逐件变浅，主件保持饱和强调色。
const CHILD_TINT_START: f64 = 0.22;
const CHILD_TINT_END: f64 = 0.72;
pub use sop_model::LABEL_GROUP_COLORS;
/// 单个实体的面数超过它就不逐面着色：几千个面光列出来就要几十秒。
const MAX_RECOLORED_FACES: u64 = 400;
/// 一次出图逐面着色的面数和分组上限，超过就整张图只按组件着色。命令次数和面数都要花时间：
/// 整机约 3000 面、73 个实体逐个着色和清除要 40 多秒，合并后一次着色约 1.6 s、清除约 2.5 s。
const MAX_RECOLORED_TOTAL: u64 = 2000;
const MAX_RECOLORED_GROUPS: usize = LABEL_GROUP_COLORS.len();
/// 局部视图的默认视角：偏高俯角便于看清腔内安装位。
const DEFAULT_YAW: f64 = 0.52;
const DEFAULT_PITCH: f64 = 0.78;
/// 备选视角里的陡俯仰，约 78°：深腔里的零件要从开口侧近乎正对着看才不被腔壁挡住。
const STEEP_PITCH: f64 = 1.36;
/// 局部装配视图填充比例：模型占满大部分画面，同时保留引线与标注边距。
const FILL_LOCAL: f64 = 0.76;
/// 放大细节白模填充比例：单个零件/组件/预制件放大特写。
const FILL_DETAIL: f64 = 0.84;
/// 带参照件的局部图只取焦点件周围一块：各方向外扩焦点件与参照件整体对角线的这个比例，
/// 焦点件很小时外扩不超过焦点件自身对角线，特写才放得大。
const LOCAL_MARGIN: f64 = 0.04;
/// 着色对照的整体与焦点对角线超过该倍率时，改为焦点及其装入座的邻域取景，避免小零件缩成像素点。
const ACCENT_WHOLE_RATIO: f64 = 2.5;

/// 决定隔离局部图的自动取景范围：
/// 尺度相当的着色对照看全焦点与参照；大参照配小焦点或爆炸图改为焦点及其装入座的邻域。
fn local_framing_bounds(
    purpose: ViewPurpose,
    style: Option<RenderStyle>,
    has_explode: bool,
    focused: Bounds,
    whole: Bounds,
    seats: Option<Bounds>,
) -> Bounds {
    if purpose != ViewPurpose::LocalAssembly {
        return whole;
    }
    let around = seats.map_or(focused, |seat| seat.union(focused));
    let span = whole.union(around);
    let keep_whole = style == Some(RenderStyle::AccentModel)
        && !has_explode
        && span.diag() <= around.diag() * ACCENT_WHOLE_RATIO;
    if keep_whole {
        span
    } else {
        around.neighborhood(span, LOCAL_MARGIN)
    }
}

/// 96 dpi 下一个像素对应的 EMU；出图按两倍分辨率。
const EMU_PER_PIXEL: f64 = 9525.0;
const PIXEL_DENSITY: f64 = 2.0;
const MAX_SIDE: f64 = 4096.0;
const MIN_SIDE: f64 = 16.0;

/// 每个焦点件发出的拾取射线数：中心加八个方向各三圈。
const RAYS_PER_FOCUS: usize = 25;
/// 一次 `view.pick` 最多 1024 条射线；焦点件多时按整件分批，同一件的射线不拆开。
const FOCUS_PER_PICK: usize = 1024 / RAYS_PER_FOCUS;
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

/// 剖切面上的命中点允许的误差，单位毫米。
const CUT_TOLERANCE: f64 = 1e-6;
/// 爆炸图复原后包围盒与原位的允许误差，按对角线长的比例。
const RESTORE_TOLERANCE: f64 = 1e-6;
/// 出图自检：算作画面内容的像素低于这个占比，视为空帧或纯色帧。
const MIN_CONTENT_SHARE: f64 = 0.005;
/// 与所在行两端像素的色差（三个通道差的和）超过它才算画面内容。
const CONTENT_DELTA: u32 = 24;
/// 出图自检：焦点件可见部分低于这个画面占比，提示可能看不清。
const MIN_FOCUS_SHARE: f64 = 0.002;

/// 持有一个已打开模型的 SolidCraft 子进程。
pub struct Renderer {
    session: Box<dyn Link>,
    version: String,
    work_dir: PathBuf,
    shots: u64,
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
    bounds: Option<Bounds>,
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
            bounds: body.get("bbox").and_then(Bounds::from_json),
        })
    }
}

/// 出图时对模型和显示状态做过的改动，出图后据此恢复。
#[derive(Default)]
struct Changes {
    isolated: bool,
    hidden: Vec<Vec<u64>>,
    colored: Vec<String>,
    /// 逐面着色的面，写法同 `appearance.assign` 的 `faces`。
    recolored: Vec<Value>,
    /// 设过识别色的组件定义。
    tagged: Vec<u64>,
    /// 画面正按识别色显示。
    identified: bool,
    /// 爆炸图移动前存的检查点。
    checkpoint: Option<u64>,
    /// 解锁前的刚性组，复原后据此核对锁定状态。
    locks: Option<Value>,
    /// 移动前的焦点件，复原后据此核对位置。
    moved: Vec<Part>,
    sectioned: bool,
}

struct Shot {
    orbit: Orbit,
    png: Vec<u8>,
    /// 出图时的焦点件；爆炸图里是移开后的位置。
    focus: Vec<Part>,
    sights: Vec<Sight>,
    /// 实际用到的爆炸位移和剖切平面，记入配方。
    explode: Option<Explode>,
    section: Option<SectionPlane>,
    shared_appearance: bool,
    shared_focus_definitions: bool,
    alternate_side: bool,
    size: [u32; 2],
}

/// 一个焦点件的拾取结果，只算落在截图内的命中。
#[derive(Clone, Default)]
struct Sight {
    /// 第一条落在自身可见表面上的命中。
    hit: Option<Hit>,
    /// 第一个可见命中落在自身上的射线数。
    seen: usize,
    /// 第一个可见命中落在别的实例上时，按遮挡实例路径计数。
    blockers: BTreeMap<String, u32>,
}

/// 拾取时对照的截图。
#[derive(Clone, Copy)]
struct Lens {
    size: [u32; 2],
    /// 射线起点至少退到目标前方的距离，单位毫米；不指定取景时为 0。
    clearance: f64,
}

#[derive(Clone)]
struct Hit {
    point: Vec3,
    path: Vec<u64>,
}

/// 剖切平面，法向为单位向量，指向被剖掉的一侧。
#[derive(Clone, Copy)]
struct Cut {
    origin: Vec3,
    normal: Vec3,
}

impl Cut {
    /// 法向已由 `validate` 确认非零。
    fn new(plane: &SectionPlane) -> Self {
        Self {
            origin: plane.origin,
            normal: scale(plane.normal, 1.0 / norm(plane.normal)),
        }
    }

    fn removes(&self, point: Vec3) -> bool {
        dot(sub(point, self.origin), self.normal) > CUT_TOLERANCE
    }

    /// 相机在被剖掉的一侧，才看得到剖面。
    fn faces(&self, orbit: Orbit) -> bool {
        dot(orbit.forward(), self.normal) <= 0.0
    }
}

struct Paths {
    focus: Vec<Vec<u64>>,
    context: Vec<Vec<u64>>,
    hidden: Vec<Vec<u64>>,
}

impl Renderer {
    /// 启动 SolidCraft 并打开模型。大装配首次打开可能需要几十分钟。
    pub fn open(exe: &Path, step: &Path, work_dir: &Path) -> Result<Self, RenderError> {
        Self::open_cancellable(exe, step, work_dir, &|| false)
    }

    /// 冷开整机可能长时间占用唯一会话。取消时丢弃尚未交付的子进程。
    pub fn open_cancellable(
        exe: &Path,
        step: &Path,
        work_dir: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self, RenderError> {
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
        sop_ingest::SolidCraft::check_version(&version, crate::solidcraft_pin()?.version)
            .map_err(RenderError::Protocol)?;
        session.tool_with_cancel(
            "open",
            json!({ "path": step_text }),
            OPEN_TIMEOUT,
            Some(cancelled),
        )?;
        Ok(Self {
            session: Box::new(session),
            version,
            work_dir,
            shots: 0,
        })
    }

    /// 探索期间停止时，中断正在等待的原生命令；后续调用不继承本轮的取消条件。
    pub fn with_cancellation<T>(
        &mut self,
        cancelled: impl Fn() -> bool + Send + 'static,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.session.set_cancel(Some(Box::new(cancelled)));
        let result = run(self);
        self.session.set_cancel(None);
        result
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// 直接调用会话里的 MCP 工具，供实测探针使用；它对模型和显示状态的改动由调用方撤回。
    pub fn tool(
        &mut self,
        name: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, RenderError> {
        self.session.tool(name, arguments, timeout)
    }

    /// 会话因超时或显示状态无法恢复而中断，需要重新打开模型。
    pub fn is_broken(&self) -> bool {
        self.session.is_broken()
    }

    /// 按要求出一张图。模型和显示状态在返回前恢复并核对；恢复失败时会话标记为中断。
    pub fn render(&mut self, request: &ViewRequest) -> Result<RenderedView, RenderError> {
        self.render_with_direction(request, false, None)
    }

    /// 正反双图的每个图位仍可调整取景，但必须保留其请求的观察侧。
    pub fn render_on_requested_side(
        &mut self,
        request: &ViewRequest,
    ) -> Result<RenderedView, RenderError> {
        self.render_with_direction(request, true, None)
    }

    /// 仅用于独立 BOM 图。行号与 focus 逐项对应，工作簿仍用 render 的底图和可编辑标注。
    pub fn render_numbered(
        &mut self,
        request: &ViewRequest,
        requested_side_only: bool,
        rows: &[u32],
    ) -> Result<RenderedView, RenderError> {
        if rows.len() != request.focus.len() || rows.contains(&0) {
            return Err(RenderError::Invalid(
                "每个焦点须对应一个有效的 BOM 行号".into(),
            ));
        }
        self.render_with_direction(request, requested_side_only, Some(rows))
    }

    fn render_with_direction(
        &mut self,
        request: &ViewRequest,
        requested_side_only: bool,
        rows: Option<&[u32]>,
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
        let shot = self.settle(staged, &changes)?;
        self.assemble(request, &paths, shot, rows)
    }

    /// 无论出图成败都恢复显示；恢复失败时会话标记为中断。
    fn settle<T>(
        &mut self,
        staged: Result<T, RenderError>,
        changes: &Changes,
    ) -> Result<T, RenderError> {
        match (staged, self.restore(changes)) {
            (staged, Ok(())) => staged,
            (staged, Err(restore)) => {
                self.session.mark_broken();
                Err(staged.err().unwrap_or(restore))
            }
        }
    }

    fn occurrence_properties(&mut self, path: &[u64]) -> Result<Value, RenderError> {
        let last = path.last().copied().unwrap_or_default();
        self.session.command(
            "occurrence.properties",
            json!({ "occurrence": last, "path": path }),
            STEP_TIMEOUT,
        )
    }

    /// 用已打开模型的 B-Rep 读取确切装配实例的世界坐标，不改变模型或显示。
    pub fn occurrence_bounds(
        &mut self,
        occurrence: &str,
    ) -> Result<CadCandidateBounds, RenderError> {
        Ok(self.placed_occurrence(occurrence)?.0)
    }

    /// 在整机中找相互接触的实体间的对齐孔，不能先把对照件排除。
    pub fn inspect_hole_stacks(&mut self) -> Result<Value, RenderError> {
        self.session
            .command("inspect.hole_stacks", json!({}), INSPECTION_TIMEOUT)
    }

    /// 用 SolidCraft 原生孔检查读取一个实体的孔、沉孔和螺纹。
    pub fn inspect_holes(&mut self, body: &str) -> Result<Value, RenderError> {
        self.session
            .command("inspect.holes", json!({ "body": body }), STEP_TIMEOUT)
    }

    /// 只查指定的两个场景实体。不排除螺纹啮合，也不向模型声明设计意图。
    pub fn inspect_interference(&mut self, shaft: &str, host: &str) -> Result<Value, RenderError> {
        self.session.command(
            "inspect.interference",
            json!({"bodies":[shaft],"against":[host],"budget_s":45,"ignore_thread_engagement":false}),
            STEP_TIMEOUT,
        )
    }

    /// 用 SolidCraft 原生干涉与间距检查比较实体。
    pub fn inspect_clearance(&mut self, params: Value) -> Result<Value, RenderError> {
        self.session
            .command("inspect.clearance", params, INSPECTION_TIMEOUT)
    }

    /// 返回同一次查询的世界坐标范围和原生属性，先核实完整路径，防止把组件定义当成实例。
    pub fn placed_occurrence(
        &mut self,
        occurrence: &str,
    ) -> Result<(CadCandidateBounds, Value), RenderError> {
        let path = parse_path(occurrence)?;
        let value = self.occurrence_properties(&path)?;
        let Bounds { min, max } = Bounds::from_placed_occurrence(&value, &path)?;
        Ok((CadCandidateBounds { min, max }, value))
    }

    fn part(&mut self, path: &[u64]) -> Result<Part, RenderError> {
        let value = self.occurrence_properties(path)?;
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
                .map(PlacedDefinition::from_body)
                .collect::<Option<Vec<_>>>()
                .filter(|bodies| {
                    !bodies.is_empty() && bodies.iter().all(|body| body.path.starts_with(path))
                })
                .ok_or_else(|| {
                    RenderError::Protocol("实例实体缺少对应的组件编号或装配路径".into())
                })?,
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
        let is_detail = request.purpose == ViewPurpose::Foolproof
            || (request.purpose == ViewPurpose::LocalAssembly && context.is_empty());
        let appearance = plan_appearance(
            request.style,
            request.purpose,
            focus,
            &request.focus,
            context,
            &paths.hidden,
        );
        let AppearancePlan {
            shared_appearance,
            shared_focus_definitions,
            ..
        } = appearance;
        self.dye(appearance, changes)?;

        // 爆炸前的焦点件位置，局部图取景时要连同装入位置一起看到。
        let seats = focus.iter().map(|part| part.bounds).reduce(Bounds::union);
        // 着色之后再移开焦点件；取景、拾取和标注都按移开后的位置。
        let explode = request
            .explode
            .as_ref()
            .map(|explode| resolve_explode(explode, focus, context))
            .transpose()?;
        let focus = match explode {
            Some(explode) => self.explode(focus, explode, changes)?,
            None => focus.to_vec(),
        };
        let focus = &focus[..];
        let cut = request.section.as_ref().map(Cut::new);
        if let Some(cut) = cut {
            changes.sectioned = true;
            self.session.command(
                "inspect.section",
                json!({ "plane": { "origin": cut.origin, "normal": cut.normal } }),
                STEP_TIMEOUT,
            )?;
        }

        let aspect = f64::from(size[0]) / f64::from(size[1]);
        let fill = if is_detail { FILL_DETAIL } else { FILL_LOCAL };
        let isolated_bounds = if isolate {
            let focused = focus
                .iter()
                .map(|part| part.bounds)
                .reduce(Bounds::union)
                .ok_or_else(|| RenderError::Invalid("局部视图至少需要一个焦点件".to_owned()))?;
            let whole = context
                .iter()
                .map(|part| part.bounds)
                .fold(focused, Bounds::union);
            if is_detail {
                // 细节放大图只按焦点件包围盒取景，直接拉近放大到安装局部/预制件。
                Some(focused)
            } else {
                Some(local_framing_bounds(
                    request.purpose,
                    request.style,
                    request.explode.is_some(),
                    focused,
                    whole,
                    seats,
                ))
            }
        } else {
            None
        };
        let chosen = request
            .view_direction
            .map(Orbit::angles_from_direction)
            .or_else(|| request.direction.map(Orbit::angles));
        let mut orbit = if let (Some(frame), Some((yaw, pitch))) = (request.framing, chosen) {
            Orbit {
                target: frame.target,
                distance: frame.distance,
                yaw,
                pitch,
            }
        } else if let Some(bounds) = isolated_bounds {
            let (yaw, pitch) = chosen.unwrap_or((DEFAULT_YAW, DEFAULT_PITCH));
            Orbit::framing(bounds, yaw, pitch, aspect, fill)
        } else {
            let fit = self.fit(aspect)?;
            // 整机图沿用取景给出的目标和距离，只换方向。
            chosen.map_or(fit, |(yaw, pitch)| Orbit { yaw, pitch, ..fit })
        };
        // 指定取景时眼点可能落进装配里；射线起点仍要退到所有显示件之前，不越过参照件。
        // 射线目标都在焦点件附近，与任一显示件的距离不超过显示件并集对角线的两倍。
        // 整机图没有现成的整体包围盒，不短于同方向自动取景时的射程。
        let clearance = match request.framing {
            None => 0.0,
            Some(_) if isolate => {
                2.0 * focus
                    .iter()
                    .chain(context)
                    .map(|part| part.bounds)
                    .reduce(Bounds::union)
                    .map_or(0.0, |shown| shown.diag())
            }
            Some(_) => 10.0 * self.fit(aspect)?.distance,
        };
        let lens = Lens { size, clearance };
        if request.side == Side::Back {
            orbit = orbit.flipped();
        }
        // 固定视线来自用户保存的相机，即使从保留侧观察也不能自动翻面。
        if request.view_direction.is_none() && cut.is_some_and(|cut| !cut.faces(orbit)) {
            orbit = orbit.flipped();
        }

        let requested_orbit = orbit;
        let visible_scope = isolate.then_some(&shown[..]);
        let all: Vec<usize> = (0..focus.len()).collect();
        // 指定了方向就不试别的视角，直接核对全部焦点件。
        let probed = if chosen.is_none() {
            probe_sample(&all, 6)
        } else {
            all.clone()
        };
        let parts = |indexes: &[usize]| -> Vec<Part> {
            indexes.iter().map(|&i| focus[i].clone()).collect()
        };
        let probe_slice = &parts(&probed)[..];
        let initial_probe =
            self.pick(orbit, lens, probe_slice, &paths.hidden, visible_scope, cut)?;
        let mut best_hits = initial_probe.iter().filter(|s| s.hit.is_some()).count();
        let mut winning_probe = initial_probe;
        // 工程师指定的方向不换成备选视角，看不到的焦点件照常列为待核项。
        if chosen.is_none() && !probe_slice.is_empty() && best_hits < probe_slice.len() {
            let candidates = fallback_orbits(orbit, isolated_bounds, aspect, fill)
                .into_iter()
                .filter(|candidate| cut.is_none_or(|cut| cut.faces(*candidate)));
            for candidate in candidates {
                if requested_side_only && dot(requested_orbit.forward(), candidate.forward()) <= 0.0
                {
                    continue;
                }
                let candidate_hits = self.pick(
                    candidate,
                    lens,
                    probe_slice,
                    &paths.hidden,
                    visible_scope,
                    cut,
                )?;
                let count = candidate_hits.iter().filter(|s| s.hit.is_some()).count();
                if count > best_hits {
                    orbit = candidate;
                    winning_probe = candidate_hits;
                    best_hits = count;
                    if best_hits == probe_slice.len() {
                        break;
                    }
                }
            }
        }
        let rest: Vec<usize> = all
            .into_iter()
            .filter(|index| !probed.contains(index))
            .collect();
        let others = self.pick(
            orbit,
            lens,
            &parts(&rest),
            &paths.hidden,
            visible_scope,
            cut,
        )?;
        let mut sights = vec![Sight::default(); focus.len()];
        for (index, sight) in probed
            .into_iter()
            .chain(rest)
            .zip(winning_probe.into_iter().chain(others))
        {
            sights[index] = sight;
        }
        let png = self.screenshot(orbit, size)?;
        Ok(Shot {
            orbit,
            png,
            focus: focus.to_vec(),
            sights,
            explode,
            section: cut.map(|cut| SectionPlane {
                origin: cut.origin,
                normal: cut.normal,
            }),
            shared_appearance,
            shared_focus_definitions,
            alternate_side: dot(requested_orbit.forward(), orbit.forward()) <= 0.0,
            size,
        })
    }

    /// 白模和强调色着色，改动先记入 changes。
    fn dye(
        &mut self,
        AppearancePlan {
            references,
            neutral_focus,
            groups: focus_colors,
            ..
        }: AppearancePlan,
        changes: &mut Changes,
    ) -> Result<(), RenderError> {
        let white_pbr = json!({
            "metallic": 0.04, "roughness": 0.78, "dielectric_ior": 1.45
        });
        let accent_pbr = json!({
            "metallic": 0.06, "roughness": 0.65, "dielectric_ior": 1.45
        });
        if !references.is_empty() {
            changes.colored.extend(references.iter().cloned());
            self.session.command(
                "appearance.assign",
                json!({
                    "components": references,
                    "color": WHITE_MODEL,
                    "pbr": white_pbr.clone(),
                }),
                STEP_TIMEOUT,
            )?;
        }
        if !neutral_focus.is_empty() {
            changes.colored.extend(neutral_focus.iter().cloned());
            self.session.command(
                "appearance.assign",
                json!({
                    "components": neutral_focus,
                    "color": WHITE_MODEL,
                    "pbr": white_pbr.clone(),
                }),
                STEP_TIMEOUT,
            )?;
        }
        let bodies = self.recolorable_bodies(&focus_colors)?;
        for group in focus_colors {
            let pbr = if group.white_pbr {
                &white_pbr
            } else {
                &accent_pbr
            };
            changes.colored.extend(group.components.iter().cloned());
            self.session.command(
                "appearance.assign",
                json!({ "components": group.components, "color": group.color, "pbr": pbr }),
                STEP_TIMEOUT,
            )?;
            let mut faces = Vec::new();
            for body in group
                .components
                .iter()
                .filter_map(|id| bodies.get(id))
                .flatten()
            {
                faces.extend(self.face_spots(body)?);
            }
            if !faces.is_empty() {
                changes.recolored.extend(faces.iter().cloned());
                self.session.command(
                    "appearance.assign",
                    json!({ "faces": faces, "color": group.color, "pbr": pbr }),
                    STEP_TIMEOUT,
                )?;
            }
        }
        changes.colored.sort();
        changes.colored.dedup();
        Ok(())
    }

    /// 各焦点定义里要逐面着色的实体：STEP 自带的面颜色盖过组件颜色，给面着色才换得掉。
    /// 引擎按名字找实体，不同定义里重名的会认错；这种和面太多的实体只按组件着色。
    fn recolorable_bodies(
        &mut self,
        groups: &[ColorGroup],
    ) -> Result<BTreeMap<String, Vec<String>>, RenderError> {
        if groups.is_empty() {
            return Ok(BTreeMap::new());
        }
        let list = self
            .session
            .command("component.list", json!({}), STEP_TIMEOUT)?;
        let DefinitionList { components } = serde_json::from_value(list)
            .map_err(|e| RenderError::Protocol(format!("component.list 无法识别：{e}")))?;
        let mut owners = BTreeMap::<&str, usize>::new();
        for name in components.iter().flat_map(|definition| &definition.bodies) {
            *owners.entry(name).or_default() += 1;
        }
        let focused: BTreeSet<&str> = groups
            .iter()
            .flat_map(|group| group.components.iter().map(String::as_str))
            .collect();
        let mut bodies = BTreeMap::<String, Vec<String>>::new();
        for definition in &components {
            let id = definition.id.to_string();
            if focused.contains(id.as_str()) {
                bodies.entry(id).or_default().extend(
                    definition
                        .bodies
                        .iter()
                        .filter(|name| owners[name.as_str()] == 1)
                        .cloned(),
                );
            }
        }
        let names: Vec<&String> = bodies.values().flatten().collect();
        if names.is_empty() {
            return Ok(bodies);
        }
        let measured =
            self.session
                .command("inspect.measure", json!({ "bodies": names }), STEP_TIMEOUT)?;
        // 引擎量不了的实体没有面数，同样只按组件着色。
        let small: BTreeMap<&str, u64> = measured["bodies"]
            .as_array()
            .ok_or_else(|| RenderError::Protocol("inspect.measure 缺少实体列表".to_owned()))?
            .iter()
            .filter_map(|body| Some((body["name"].as_str()?, body["kernel"]["faces"].as_u64()?)))
            .filter(|(_, count)| *count <= MAX_RECOLORED_FACES)
            .collect();
        for names in bodies.values_mut() {
            names.retain(|name| small.contains_key(name.as_str()));
        }
        bodies.retain(|_, names| !names.is_empty());
        let recolored_groups = groups
            .iter()
            .filter(|group| group.components.iter().any(|id| bodies.contains_key(id)))
            .count();
        if small.values().sum::<u64>() > MAX_RECOLORED_TOTAL
            || recolored_groups > MAX_RECOLORED_GROUPS
        {
            bodies.clear();
        }
        Ok(bodies)
    }

    /// 实体每个面上的一点。面名在不同实体间会重复，一条命令里混用几个实体的面只能按点指定。
    fn face_spots(&mut self, body: &str) -> Result<Vec<Value>, RenderError> {
        let result = self
            .session
            .command("model.faces", json!({"body":body}), STEP_TIMEOUT)?;
        let faces = result["faces"]
            .as_array()
            .ok_or_else(|| RenderError::Protocol("model.faces 缺少面列表".into()))?;
        let mut spots = Vec::with_capacity(faces.len());
        for face in faces {
            match face.get("point") {
                // 此面没有可拾取点，保留已设置的组件颜色。形心可能在孔中。
                Some(Value::Null) => continue,
                Some(Value::Array(point))
                    if point.len() == 3 && point.iter().all(Value::is_number) =>
                {
                    spots.push(json!({"body":body,"point":point}));
                }
                _ => {
                    return Err(RenderError::Protocol(format!(
                        "model.faces 返回的实体 {body} 面坐标无效"
                    )));
                }
            }
        }
        Ok(spots)
    }

    /// 存检查点，解开刚性组，再把焦点件沿世界坐标平移，返回移开后重查的焦点件。导入的装配由
    /// 刚性组整体固定，不解锁时内层实例移动会被拒。检查点之后的改动由 `restore` 一并撤回并核对。
    fn explode(
        &mut self,
        focus: &[Part],
        explode: Explode,
        changes: &mut Changes,
    ) -> Result<Vec<Part>, RenderError> {
        let offset = offset_of(explode);
        let checkpoint = self
            .session
            .command("edit.checkpoint", json!({}), STEP_TIMEOUT)?
            .get("checkpoint")
            .and_then(Value::as_u64)
            .ok_or_else(|| RenderError::Protocol("edit.checkpoint 没有返回编号".to_owned()))?;
        changes.checkpoint = Some(checkpoint);
        changes.moved = focus.to_vec();
        let locks = self.rigid_groups()?;
        let components: Vec<Value> = locks
            .as_array()
            .into_iter()
            .flatten()
            .map(|group| group["component"].clone())
            .collect();
        changes.locks = Some(locks);
        for component in components {
            self.session.command(
                "component.unlock",
                json!({ "component": component }),
                STEP_TIMEOUT,
            )?;
        }
        let refused = |part: &Part, why: &str| RenderError::Command {
            name: "occurrence.move".to_owned(),
            message: format!("焦点件 {} {why}，无法爆炸", join(&part.path)),
        };
        for part in movable(focus) {
            let reply = self.session.command(
                "occurrence.move",
                json!({
                    "occurrence": part.path.last().copied().unwrap_or_default(),
                    "path": part.path,
                    "space": "world",
                    "translate": offset,
                    "move_grounded": true,
                }),
                STEP_TIMEOUT,
            )?;
            // 被关节固定的零件，SolidCraft 放回原处并回 `reverted: true`，不报错。
            if reply.get("reverted").and_then(Value::as_bool) == Some(true) {
                return Err(refused(part, "被关节固定"));
            }
        }
        // 全部焦点件都核对，包括随上级移动、没有单独移的下级，预期都是原位置加位移。
        let mut moved = Vec::with_capacity(focus.len());
        for part in focus {
            let now = self.part(&part.path)?;
            if !same_place(now.bounds, part.bounds.shifted(offset)) {
                return Err(refused(part, "移动后不在预期位置"));
            }
            moved.push(now);
        }
        Ok(moved)
    }

    /// 设计里的刚性组，每个导入一行。
    fn rigid_groups(&mut self) -> Result<Value, RenderError> {
        let mut reply = self.session.command(
            "joint.list",
            json!({"exclude_rigid_groups":true}),
            STEP_TIMEOUT,
        )?;
        match reply.get("rigid_groups") {
            Some(Value::Array(_)) => Ok(reply["rigid_groups"].take()),
            None if reply["joints"].is_array() => Ok(json!([])),
            _ => Err(RenderError::Protocol("joint.list 的刚性组数据无效".into())),
        }
    }

    /// 还原爆炸图前的检查点，核对焦点件回到原位、刚性组与解锁前相同。
    fn undo_explode(&mut self, checkpoint: u64, changes: &Changes) -> Result<(), RenderError> {
        let reply = self.session.command(
            "edit.restore_checkpoint",
            json!({ "checkpoint": checkpoint }),
            STEP_TIMEOUT,
        )?;
        if reply.get("restored").and_then(Value::as_bool) != Some(true) {
            return Err(RenderError::Restore("爆炸图的检查点没有还原".to_owned()));
        }
        for part in &changes.moved {
            let now = self.part(&part.path)?;
            if !same_place(now.bounds, part.bounds) {
                return Err(RenderError::Restore(format!(
                    "爆炸图移开的实例 {} 没有回到原位",
                    join(&part.path)
                )));
            }
        }
        if let Some(locks) = &changes.locks
            && self.rigid_groups()? != *locks
        {
            return Err(RenderError::Restore(
                "爆炸图复原后刚性组与解锁前不同".to_owned(),
            ));
        }
        Ok(())
    }

    fn visibility(&mut self, params: Value) -> Result<(), RenderError> {
        self.session
            .command("browser.visibility", params, STEP_TIMEOUT)
            .map(drop)
    }

    fn screenshot(&mut self, orbit: Orbit, size: [u32; 2]) -> Result<Vec<u8>, RenderError> {
        // 中断的会话可能已写文件但未回复；重开也不能用回同一个输出路径。
        let scratch = tempfile::Builder::new()
            .prefix("shot-")
            .tempdir_in(&self.work_dir)?;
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
        let png = match fs::read(&path) {
            Ok(png) => png,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(RenderError::Protocol("SolidCraft 未写出本次截图".into()));
            }
            Err(e) => return Err(e.into()),
        };
        crate::png::complete(&png)
            .ok_or_else(|| RenderError::Protocol("截图 PNG 不完整或损坏".into()))?;
        validate_screenshot(&png, size)?;
        Ok(png)
    }

    /// SolidCraft 对整个装配的自动取景。
    fn fit(&mut self, aspect: f64) -> Result<Orbit, RenderError> {
        let fit = self.session.command(
            "render.camera.fit",
            json!({ "aspect": aspect }),
            STEP_TIMEOUT,
        )?;
        Orbit::from_fit(&fit)
    }

    /// 沿视线向每个焦点件发一束射线，记下第一条落在该零件可见表面上的命中，以及看到它的射线数。
    /// 有剖切时，射线从剖切面起算，被剖掉一侧的命中不算。
    fn pick(
        &mut self,
        orbit: Orbit,
        lens: Lens,
        focus: &[Part],
        hidden: &[Vec<u64>],
        shown: Option<&[Vec<u64>]>,
        cut: Option<Cut>,
    ) -> Result<Vec<Sight>, RenderError> {
        if focus.is_empty() {
            return Ok(Vec::new());
        }
        let forward = orbit.forward();
        let (right, up) = (orbit.right(), orbit.up());
        let [width, height] = lens.size;
        let in_frame = |point: Vec3| {
            let [x, y] = orbit.project(point, width, height);
            (0.0..f64::from(width)).contains(&x) && (0.0..f64::from(height)).contains(&y)
        };
        let reach = (10.0 * orbit.distance).max(lens.clearance)
            + focus
                .iter()
                .map(|part| part.bounds)
                .reduce(Bounds::union)
                .map_or(0.0, |bounds| bounds.diag());
        let mut rays = Vec::with_capacity(focus.len() * RAYS_PER_FOCUS);
        for part in focus {
            let center = part.bounds.center();
            let (half_width, half_height) = half_extent(part.bounds, right, up);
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
            rays.extend(targets.into_iter().map(|target| {
                // 引擎只在射线穿过剖切面时返回封口，起点不能截在剖切面上。
                let origin = sub(target, scale(forward, reach));
                json!({ "origin": origin, "dir": forward })
            }));
        }
        let mut entries = Vec::with_capacity(rays.len());
        for batch in rays.chunks(FOCUS_PER_PICK * RAYS_PER_FOCUS) {
            let value = self.session.command(
                "view.pick",
                json!({ "rays": batch, "all": true }),
                STEP_TIMEOUT,
            )?;
            entries.extend(viewer::verified_hits(
                self.session.as_mut(),
                value,
                batch.len(),
            )?);
        }

        let mut sights = Vec::with_capacity(focus.len());
        for (part, chunk) in focus.iter().zip(entries.chunks(RAYS_PER_FOCUS)) {
            let mut sight = Sight::default();
            for entry in chunk {
                let hits = visible_hits(entry, hidden, shown, cut)?;
                let Some(first) = hits.first() else {
                    continue;
                };
                // 截图之外的命中既不算看得见，也不算遮挡。
                if !in_frame(first.point) {
                    continue;
                }
                if first.path.starts_with(&part.path) {
                    sight.seen += 1;
                    // 优先保留直属实体的可见命中，其次是按射线顺序遇到的第一处下级表面。
                    if sight
                        .hit
                        .as_ref()
                        .is_none_or(|kept| kept.path != part.path && first.path == part.path)
                    {
                        sight.hit = Some(first.clone());
                    }
                } else if hits
                    .iter()
                    .skip(1)
                    .any(|hit| hit.path.starts_with(&part.path))
                {
                    // 这条射线后面确实命中焦点件，前面的可见实例才算遮挡，包围盒空角旁路过的件不算。
                    *sight.blockers.entry(join(&first.path)).or_insert(0) += 1;
                }
            }
            sights.push(sight);
        }
        Ok(sights)
    }

    /// 尝试恢复全部改动，返回第一个失败。先撤剖切和爆炸，再撤显示上的改动。
    fn restore(&mut self, changes: &Changes) -> Result<(), RenderError> {
        let mut results = Vec::new();
        if changes.sectioned {
            results.push(
                self.session
                    .command("inspect.section", json!({ "clear": true }), STEP_TIMEOUT)
                    .map(drop),
            );
        }
        if let Some(checkpoint) = changes.checkpoint {
            results.push(self.undo_explode(checkpoint, changes));
        }
        if changes.isolated {
            results.push(self.visibility(json!({ "visible": true, "unisolate": true })));
        }
        if !changes.hidden.is_empty() {
            results.push(self.visibility(json!({ "visible": true, "paths": changes.hidden })));
        }
        if !changes.recolored.is_empty() {
            results.push(
                self.session
                    .command(
                        "appearance.assign",
                        json!({ "faces": changes.recolored, "color": null }),
                        STEP_TIMEOUT,
                    )
                    .map(drop),
            );
        }
        if !changes.colored.is_empty() {
            results.push(
                self.session
                    .command(
                        "appearance.assign",
                        json!({ "components": changes.colored, "color": null }),
                        STEP_TIMEOUT,
                    )
                    .map(drop),
            );
        }
        if changes.identified {
            results.push(self.identify(false));
        }
        for component in &changes.tagged {
            results.push(
                self.session
                    .command(
                        "component.set_color",
                        json!({ "component": component }),
                        STEP_TIMEOUT,
                    )
                    .map(drop),
            );
        }
        match results.into_iter().find_map(Result::err) {
            Some(error @ RenderError::Restore(_)) => Err(error),
            Some(error) => Err(RenderError::Restore(error.to_string())),
            None => Ok(()),
        }
    }

    /// 临时按组件识别色显示，不改外观。
    fn identify(&mut self, enabled: bool) -> Result<(), RenderError> {
        self.session
            .command(
                "inspect.colored_components",
                json!({ "enabled": enabled }),
                STEP_TIMEOUT,
            )
            .map(drop)
    }

    fn assemble(
        &self,
        request: &ViewRequest,
        paths: &Paths,
        mut shot: Shot,
        rows: Option<&[u32]>,
    ) -> Result<RenderedView, RenderError> {
        let size = shot.size;
        let mut anchors = Vec::new();
        let mut verified = Vec::new();
        let mut findings = Vec::new();
        if shot.shared_appearance {
            let message = if request.style == Some(RenderStyle::AccentModel) {
                "焦点与参照复用同一组件，共享定义的部分以白模展示，无法单独着色。请按实例标注核对，或分图出图。"
            } else {
                "焦点与参照复用同一组件，图片以白模展示。请按实例标注核对，或仅指定焦点件重新出图。"
            };
            findings.push(Finding {
                id: format!("render:{}:shared-appearance", request.view_id),
                severity: Severity::Review,
                page_id: None,
                target: FieldRef::Panel {
                    id: request.view_id.clone(),
                },
                message: message.to_owned(),
                expected: None,
                actual: None,
                sources: Vec::new(),
            });
        }
        if shot.shared_focus_definitions {
            findings.push(panel_finding(
                &request.view_id,
                "shared-focus-definition",
                "多个焦点复用同一组件定义，SolidCraft 按组件定义着色，无法分别配色；重复组件已合并同色或保留白模，请核对标注或分图出图。",
            ));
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
        let picked = if shot.explode.is_some() {
            "爆炸位移后视线拾取命中可见表面"
        } else {
            "视线拾取命中可见表面"
        };
        let labels = callout_labels(&shot.focus, &request.focus, request.style);
        let mut instances = Vec::with_capacity(shot.focus.len());
        for (index, ((part, text), target)) in shot
            .focus
            .iter()
            .zip(labels)
            .zip(&request.focus)
            .enumerate()
        {
            let id = callout_id(&request.callout_prefix, &part.path);
            let hit = shot.sights.get(index).and_then(|sight| sight.hit.clone());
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
                    note: Some(format!("SolidCraft {} {picked}", self.version)),
                });
            }
            let name = target
                .label
                .clone()
                .unwrap_or_else(|| display_name(&part.name).to_owned());
            let mark = Mark {
                id,
                text,
                tip: shot.orbit.project(point, size[0], size[1]),
                anchored: hit.is_some(),
            };
            instances.push(CalloutInstance {
                name,
                path: join(&part.path),
                label_definition: match part.definitions.as_slice() {
                    [definition] if explicit_label(target, request.style).is_some() => {
                        Some(definition.id)
                    }
                    _ => None,
                },
                mark,
            });
        }
        let occlusions = shot
            .sights
            .iter()
            .enumerate()
            .filter(|(_, sight)| sight.seen < RAYS_PER_FOCUS && !sight.blockers.is_empty())
            .filter_map(|(index, sight)| {
                let focus = join(&shot.focus.get(index)?.path);
                let mut blockers: Vec<(&String, &u32)> = sight.blockers.iter().collect();
                blockers.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
                Some(FocusOcclusion {
                    focus,
                    blockers: blockers
                        .into_iter()
                        .take(3)
                        .map(|(path, _)| path.clone())
                        .collect(),
                })
            })
            .collect::<Vec<_>>();
        let blocked_by = |path: &str| -> Option<String> {
            let found = occlusions.iter().find(|item| item.focus == path)?;
            Some(found.blockers.join("、"))
        };
        let grouping = match request.purpose {
            ViewPurpose::LocalAssembly => CalloutGrouping::Explicit,
            _ => CalloutGrouping::None,
        };
        let (mut marks, mut missed) = callout_marks(&instances, grouping, &blocked_by);
        let mut layout = plan::layout(request.rect, size, &request.view_id, &marks);
        if layout.crowded
            && !matches!(
                request.purpose,
                ViewPurpose::LocalAssembly | ViewPurpose::PerHole
            )
        {
            (marks, missed) = callout_marks(&instances, CalloutGrouping::ByName, &blocked_by);
            layout = plan::layout(request.rect, size, &request.view_id, &marks);
        }
        findings.extend(missed);
        if rows.is_none() {
            findings.extend(layout.findings);
        }
        findings.extend(self_check(request, &shot, size));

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
            style: request.style,
            direction: request.direction,
            resolution: size,
            crop: None,
            units: LengthUnit::Millimeter,
            intent: request.intent.clone(),
            side: request.side,
            verified,
            explode: shot.explode,
            section: shot.section,
        };
        let content_share = content_share(&shot.png).unwrap_or(0.0);
        let focus_share = if request.purpose == ViewPurpose::Overview {
            0.0
        } else {
            focus_share(&shot, size)
        };
        let visible_focus = shot
            .sights
            .iter()
            .filter(|sight| sight.hit.is_some())
            .count();
        let metrics = crate::RenderMetrics {
            content_share,
            focus_share,
            visible_focus,
            focus_count: shot.focus.len(),
        };
        // 空图、占比和可见性都按未标记的帧判定，不能让编号替代零件通过自检。
        if let Some(rows) = rows {
            let protected = shot
                .focus
                .iter()
                .filter_map(|part| marked::local_area(shot.orbit, size, part.bounds))
                .collect::<Vec<_>>();
            let rect = request.rect;
            let numbers = layout
                .callouts
                .iter()
                .filter_map(|callout| {
                    // 同定义、同标签的多处零件可能已合并。按锚点 ID 找回实际选中的代表件。
                    let id = callout.anchor_id.as_ref()?;
                    let i = instances.iter().position(|item| &item.mark.id == id)?;
                    let tip = instances[i].mark.tip;
                    let area = callout.rect;
                    let preferred = [
                        f64::from(area.x - rect.x + area.cx / 2) / f64::from(rect.cx)
                            * f64::from(size[0]),
                        f64::from(area.y - rect.y + area.cy / 2) / f64::from(rect.cy)
                            * f64::from(size[1]),
                    ];
                    let color = label_group_color(request.focus.get(i))
                        .map_or([23, 47, 67], marked::parse_color);
                    Some(crate::overlay::Number {
                        row: rows[i],
                        color,
                        tip,
                        preferred,
                    })
                })
                .collect::<Vec<_>>();
            let mut skipped = crate::overlay::number_local(&mut shot.png, &protected, &numbers)?;
            if !skipped.is_empty() {
                skipped.sort_unstable();
                skipped.dedup();
                let listed = skipped
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join("、");
                findings.push(panel_finding(
                    &request.view_id,
                    "label-space",
                    &format!(
                        "图中没有足够的标注空间，第{listed}行有引线未画，请缩小视图或分图出图"
                    ),
                ));
            }
        }
        Ok(RenderedView {
            view: View {
                id: request.view_id.clone(),
                purpose: request.purpose,
                source: ViewSource::Cad {
                    recipe: Box::new(recipe),
                },
                datum_id: None,
                anchors,
            },
            png: shot.png,
            callouts: layout.callouts,
            findings,
            metrics,
            occlusions,
        })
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

/// 参照里还有不属于任何焦点件的同定义放置，这个定义就无法单独着色。
fn shared_outside_focus(
    id: u64,
    references: &BTreeMap<u64, BTreeSet<&[u64]>>,
    own: &BTreeSet<&[u64]>,
) -> bool {
    references
        .get(&id)
        .is_some_and(|paths| !paths.is_subset(own))
}

/// `component.list` 里逐面着色要用的部分。
#[derive(Deserialize)]
struct DefinitionList {
    components: Vec<DefinitionBodies>,
}

#[derive(Deserialize)]
struct DefinitionBodies {
    id: u64,
    #[serde(default)]
    bodies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ColorGroup {
    components: Vec<String>,
    color: String,
    white_pbr: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct AppearancePlan {
    /// 参照件用的组件定义，统一涂工程白模色。
    references: Vec<String>,
    /// 无法安全着色、需要显式保持白模的焦点定义。
    neutral_focus: Vec<String>,
    /// 按顺序执行的焦点着色命令分组。
    groups: Vec<ColorGroup>,
    /// 焦点与参照共享组件定义。
    shared_appearance: bool,
    /// 多个焦点组共享组件定义，无法分别配色。
    shared_focus_definitions: bool,
}

/// 生成外观着色命令。SolidCraft 0.63 的颜色落在组件定义及其面上，不分实例，所以先按定义归并，
/// 有冲突的定义保守保留白模并在出图结果里告警。
fn plan_appearance(
    style: Option<RenderStyle>,
    purpose: ViewPurpose,
    focus: &[Part],
    targets: &[crate::FocusTarget],
    context: &[Part],
    hidden: &[Vec<u64>],
) -> AppearancePlan {
    let reference_definitions = definitions_by_id(context, hidden);
    let references: Vec<String> = reference_definitions.keys().map(u64::to_string).collect();
    let own: BTreeSet<&[u64]> = focus
        .iter()
        .flat_map(|part| part.visible_definitions(hidden))
        .map(|body| body.path.as_slice())
        .collect();
    let neutral_focus: BTreeSet<u64> = focus
        .iter()
        .flat_map(|part| part.visible_definitions(hidden))
        .map(|body| body.id)
        .filter(|id| shared_outside_focus(*id, &reference_definitions, &own))
        .collect();
    let shared_appearance = !neutral_focus.is_empty();
    if style == Some(RenderStyle::AccentModel) {
        plan_accent(
            focus,
            targets,
            hidden,
            references,
            &neutral_focus,
            shared_appearance,
        )
    } else {
        plan_classic(
            style,
            purpose,
            context.is_empty(),
            focus,
            hidden,
            references,
            neutral_focus,
            shared_appearance,
        )
    }
}

/// 既有默认配色与 WhiteModel 的行为保持不变。
#[allow(clippy::too_many_arguments)]
fn plan_classic(
    style: Option<RenderStyle>,
    purpose: ViewPurpose,
    context_empty: bool,
    focus: &[Part],
    hidden: &[Vec<u64>],
    references: Vec<String>,
    neutral_focus: BTreeSet<u64>,
    shared_appearance: bool,
) -> AppearancePlan {
    let white = style == Some(RenderStyle::WhiteModel) && context_empty;
    let mut assigned = neutral_focus;
    let mut focus_groups: Vec<(&str, Vec<String>)> = Vec::new();
    for part in focus {
        let ids: Vec<String> = part
            .visible_definitions(hidden)
            .filter(|body| assigned.insert(body.id))
            .map(|body| body.id.to_string())
            .collect();
        if ids.is_empty() {
            continue;
        }
        // 同类件沿用同一配色，命令只传组件 ID，不用名称定位。
        let key = display_name(&part.name);
        if let Some((_, group)) = focus_groups.iter_mut().find(|(name, _)| *name == key) {
            group.extend(ids);
        } else {
            focus_groups.push((key, ids));
        }
    }
    let is_detail = purpose == ViewPurpose::Foolproof
        || (purpose == ViewPurpose::LocalAssembly && context_empty);
    let pure_white_detail = is_detail && context_empty && focus_groups.len() == 1;
    let groups = focus_groups
        .into_iter()
        .enumerate()
        .map(|(idx, (_, components))| ColorGroup {
            components,
            color: if white || pure_white_detail {
                WHITE_MODEL.to_owned()
            } else {
                FOCUS_PALETTE[idx % FOCUS_PALETTE.len()].to_owned()
            },
            white_pbr: white,
        })
        .collect();
    AppearancePlan {
        references,
        neutral_focus: Vec::new(),
        groups,
        shared_appearance,
        shared_focus_definitions: false,
    }
}

#[derive(Debug, Clone)]
struct Entity {
    id: u64,
    direct: bool,
    bounds: Option<Bounds>,
}

#[derive(Debug, Clone)]
struct FocusGroup<'a> {
    entities: Vec<Entity>,
    label: Option<&'a str>,
    /// 显式标签前缀指定的固定颜色；普通标签与无标签按既有调色板着色。
    fixed_color: Option<&'static str>,
}

/// 只从显式标签的前缀取色，完整标签不参与实例身份或归并。
fn label_group_color(target: Option<&crate::FocusTarget>) -> Option<&'static str> {
    let label = target?.label.as_deref()?;
    LABEL_GROUP_COLORS
        .iter()
        .find_map(|(prefix, color, _)| label.starts_with(prefix).then_some(*color))
}

/// 先在整组中固定配色，再从中取局部子集，避免第二张图从首色重新排起。
pub fn group_assembly_targets(targets: &mut [crate::FocusTarget]) {
    let free: Vec<_> = LABEL_GROUP_COLORS
        .iter()
        .filter(|(_, color, _)| {
            !targets
                .iter()
                .any(|t| label_group_color(Some(t)) == Some(color))
        })
        .map(|(prefix, ..)| *prefix)
        .collect();
    let mut palette = free
        .iter()
        .copied()
        .chain(LABEL_GROUP_COLORS.iter().map(|(p, ..)| *p).cycle());
    let mut groups = BTreeMap::new();
    for target in targets {
        if label_group_color(Some(target)).is_some() {
            continue;
        }
        let label = target
            .label
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&target.occurrence);
        let prefix = groups
            .entry(label.to_owned())
            .or_insert_with(|| palette.next().unwrap_or_default());
        target.label = Some(format!("{prefix}{label}"));
    }
}

fn entity_weight(entity: &Entity) -> f64 {
    entity.bounds.map_or(0.0, |bounds| {
        let size = std::array::from_fn::<f64, 3, _>(|i| (bounds.max[i] - bounds.min[i]).max(0.0));
        let volume = size[0] * size[1] * size[2];
        if volume > 0.0 && volume.is_finite() {
            volume
        } else {
            let diagonal = bounds.diag();
            if diagonal.is_finite() { diagonal } else { 0.0 }
        }
    })
}

fn main_entity(entities: &[Entity]) -> usize {
    let mut best = 0;
    for (index, entity) in entities.iter().enumerate().skip(1) {
        let current = &entities[best];
        let better = match (entity.direct, current.direct) {
            (true, false) => true,
            (false, true) => false,
            _ => entity_weight(entity) > entity_weight(current),
        };
        if better {
            best = index;
        }
    }
    best
}

fn tint_amount(rank: usize, total: usize) -> f64 {
    if total <= 1 {
        (CHILD_TINT_START + CHILD_TINT_END) / 2.0
    } else {
        CHILD_TINT_START + (CHILD_TINT_END - CHILD_TINT_START) * rank as f64 / (total - 1) as f64
    }
}

/// 把颜色按比例混向白色，保持与主件同色系，又让主件保持最深的强调色。
fn blend_with_white(color: &str, amount: f64) -> String {
    let hex = color.strip_prefix('#').unwrap_or(color);
    let amount = amount.clamp(0.0, 1.0);
    let channel = |start: usize| -> u8 {
        let raw = hex
            .get(start..start + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .unwrap_or(128);
        (f64::from(raw) + (255.0 - f64::from(raw)) * amount)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    format!("#{:02X}{:02X}{:02X}", channel(0), channel(2), channel(4))
}

fn plan_accent(
    focus: &[Part],
    targets: &[crate::FocusTarget],
    hidden: &[Vec<u64>],
    references: Vec<String>,
    neutral_focus: &BTreeSet<u64>,
    shared_appearance: bool,
) -> AppearancePlan {
    let mut raw_groups: Vec<FocusGroup<'_>> = Vec::new();
    for (index, part) in focus.iter().enumerate() {
        let fixed_color = label_group_color(targets.get(index));
        let mut entities: Vec<Entity> = Vec::new();
        for body in part.visible_definitions(hidden) {
            if neutral_focus.contains(&body.id) {
                continue;
            }
            let direct = body.path == part.path;
            if let Some(existing) = entities.iter_mut().find(|entity| entity.id == body.id) {
                existing.direct |= direct;
                if entity_weight(&Entity {
                    id: existing.id,
                    direct: existing.direct,
                    bounds: body.bounds,
                }) > entity_weight(existing)
                {
                    existing.bounds = body.bounds;
                }
            } else {
                entities.push(Entity {
                    id: body.id,
                    direct,
                    bounds: body.bounds,
                });
            }
        }
        if !entities.is_empty() {
            raw_groups.push(FocusGroup {
                entities,
                label: targets
                    .get(index)
                    .and_then(|target| target.label.as_deref()),
                fixed_color,
            });
        }
    }

    // 多实例预制件共享同一组定义：定义级着色本来就只能同色，合并成一个色系并告警；
    // 标签完全相同且指定了颜色的，本来就要求同色，不告警。
    let mut groups: Vec<FocusGroup<'_>> = Vec::new();
    let mut shared_focus_definitions = false;
    for group in raw_groups {
        let ids: BTreeSet<u64> = group.entities.iter().map(|entity| entity.id).collect();
        let same = groups.iter().find(|existing| {
            existing.entities.len() == ids.len()
                && existing
                    .entities
                    .iter()
                    .all(|entity| ids.contains(&entity.id))
        });
        if let Some(existing) = same {
            if group.fixed_color.is_none() || existing.label != group.label {
                shared_focus_definitions = true;
            }
            if existing.fixed_color == group.fixed_color {
                continue;
            }
            // 同一组定义要求不同颜色时，交给下面的共享冲突处理留白。
        }
        groups.push(group);
    }

    // 不同焦点组部分共享定义时无法分别配色，共享定义显式留作白模，其余照常着色。
    let mut occurrences = BTreeMap::<u64, usize>::new();
    for group in &groups {
        for entity in &group.entities {
            *occurrences.entry(entity.id).or_default() += 1;
        }
    }
    let overlaps: BTreeSet<u64> = occurrences
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(id, _)| *id)
        .collect();
    if !overlaps.is_empty() {
        shared_focus_definitions = true;
    }
    for group in &mut groups {
        group
            .entities
            .retain(|entity| !overlaps.contains(&entity.id));
    }
    groups.retain(|group| !group.entities.is_empty());

    let mut colors = Vec::new();
    let mut palette_index = 0usize;
    for group in &groups {
        if let Some(color) = group.fixed_color {
            colors.push(ColorGroup {
                components: group
                    .entities
                    .iter()
                    .map(|entity| entity.id.to_string())
                    .collect(),
                color: color.to_owned(),
                white_pbr: false,
            });
            continue;
        }
        let main = main_entity(&group.entities);
        // 局部对照优先用橙、蓝，避免橙与赭在阴影下难以辨认。
        let shifted = match palette_index % FOCUS_PALETTE.len() {
            1 => 3,
            3 => 1,
            other => other,
        };
        palette_index += 1;
        let base = FOCUS_PALETTE[shifted];
        let children: Vec<&Entity> = group
            .entities
            .iter()
            .enumerate()
            .filter(|(position, _)| *position != main)
            .map(|(_, entity)| entity)
            .collect();
        let mut buckets: Vec<(String, Vec<String>)> =
            vec![(base.to_owned(), vec![group.entities[main].id.to_string()])];
        for (rank, child) in children.iter().enumerate() {
            let color = blend_with_white(base, tint_amount(rank, children.len()));
            if let Some((_, components)) = buckets.iter_mut().find(|(value, _)| *value == color) {
                components.push(child.id.to_string());
            } else {
                buckets.push((color, vec![child.id.to_string()]));
            }
        }
        colors.extend(buckets.into_iter().map(|(color, components)| ColorGroup {
            components,
            color,
            white_pbr: false,
        }));
    }

    AppearancePlan {
        references,
        neutral_focus: overlaps.iter().map(u64::to_string).collect(),
        groups: colors,
        shared_appearance,
        shared_focus_definitions,
    }
}

impl ViewRequest {
    /// 选件与下级同时作为焦点时，锚点的归属由选件路径决定，命中路径仍是实际可见表面。
    pub fn focus_anchor_id(&self, occurrence: &str) -> Result<String, RenderError> {
        Ok(callout_id(&self.callout_prefix, &parse_path(occurrence)?))
    }

    /// 不打开模型先检查出图要求，便于在排队前拒绝。
    pub fn check(&self) -> Result<(), RenderError> {
        validate(self).map(|_| ())
    }
}

fn validate(request: &ViewRequest) -> Result<Paths, RenderError> {
    // 剖切不能再用背面或双面指令反转视线。
    if request.section.is_some() && request.side != Side::Front {
        return Err(RenderError::Invalid(
            "剖视图的 side 只能为 front，请用 viewDirection 指定观察方向".to_owned(),
        ));
    }
    if let Some(frame) = request.framing {
        if request.direction.is_none() && request.view_direction.is_none() {
            return Err(RenderError::Invalid(
                "指定取景范围时请同时指定 direction 或 viewDirection".into(),
            ));
        }
        if !frame.target.iter().all(|v| v.is_finite())
            || !frame.distance.is_finite()
            || frame.distance <= 0.0
        {
            return Err(RenderError::Invalid(
                "取景中心须为有效世界坐标，距离须大于 0 毫米".into(),
            ));
        }
    }
    if let Some(direction) = request.view_direction {
        if request.direction.is_some() {
            return Err(RenderError::Invalid(
                "固定机位与自定义观察方向只能选一个".to_owned(),
            ));
        }
        if request.side != Side::Front {
            return Err(RenderError::Invalid(
                "给了观察方向时 side 只能为 front".to_owned(),
            ));
        }
        if !nonzero(direction) {
            return Err(RenderError::Invalid("观察方向无效".to_owned()));
        }
    }
    if request.side == Side::Both {
        return Err(RenderError::Invalid("双面请分别出正面和背面".to_owned()));
    }
    if request.purpose == ViewPurpose::Overview
        && (request.style.is_some() || request.direction.is_some())
    {
        return Err(RenderError::Invalid(
            "白模、强调色样式和固定机位仅适用于局部图".to_owned(),
        ));
    }
    if request.purpose != ViewPurpose::Overview && request.focus.is_empty() {
        return Err(RenderError::Invalid(
            "局部视图至少需要一个焦点件".to_owned(),
        ));
    }
    if request.rect.cx <= 0 || request.rect.cy <= 0 {
        return Err(RenderError::Invalid("面板尺寸无效".to_owned()));
    }
    if !request.focus.is_empty() && request.rect.cy < plan::BOX_HEIGHT {
        return Err(RenderError::Invalid(
            "图位太矮，无法放下标注框，请选择更高的图位".to_owned(),
        ));
    }
    if let Some(explode) = &request.explode {
        if request.focus.is_empty() {
            return Err(RenderError::Invalid("爆炸图至少需要一个焦点件".to_owned()));
        }
        match explode.direction {
            Some(direction) if !nonzero(direction) => {
                return Err(RenderError::Invalid("爆炸方向无效".to_owned()));
            }
            None if request.context.is_empty() => {
                return Err(RenderError::Invalid(
                    "爆炸图不给方向时需要参照件".to_owned(),
                ));
            }
            _ => {}
        }
        if let Some(distance) = explode.distance
            && (!distance.is_finite() || distance <= 0.0)
        {
            return Err(RenderError::Invalid("爆炸距离要大于 0".to_owned()));
        }
    }
    if let Some(section) = &request.section
        && (!section.origin.iter().all(|v| v.is_finite()) || !nonzero(section.normal))
    {
        return Err(RenderError::Invalid("剖切平面无效".to_owned()));
    }
    let focus = parse_all(
        request
            .focus
            .iter()
            .map(|target| target.occurrence.as_str()),
    )?;
    let mut unique = HashSet::new();
    if focus.iter().any(|path| !unique.insert(path)) {
        return Err(RenderError::Invalid("同一装配实例只需标注一次".into()));
    }
    Ok(Paths {
        focus,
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

/// 让排队校验和 SolidCraft 调用使用同一套实例路径解析。
pub fn canonical_occurrence_path(text: &str) -> Result<String, RenderError> {
    parse_path(text).map(|path| join(&path))
}

fn join(path: &[u64]) -> String {
    path.iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join("/")
}

/// 有界的工作表形状名，不用输入顺序、名称或可能随视角变化的拾取子路径。
fn callout_id(prefix: &str, path: &[u64]) -> String {
    let digest = Sha256::digest(join(path).as_bytes());
    let suffix = u128::from_be_bytes(std::array::from_fn(|i| digest[i]));
    format!("{prefix}occ_{suffix:032x}")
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

fn explicit_label(target: &crate::FocusTarget, style: Option<RenderStyle>) -> Option<&str> {
    let text = target.label.as_deref()?;
    let text = if style == Some(RenderStyle::AccentModel) {
        LABEL_GROUP_COLORS
            .iter()
            .find_map(|(prefix, ..)| text.strip_prefix(prefix))
            .unwrap_or(text)
    } else {
        text
    };
    (!text.trim().is_empty()).then_some(text)
}

fn callout_labels(
    parts: &[Part],
    targets: &[crate::FocusTarget],
    style: Option<RenderStyle>,
) -> Vec<String> {
    let selected: Vec<_> = parts
        .iter()
        .zip(targets)
        .map(|(part, target)| {
            let label = explicit_label(target, style);
            (
                part,
                label.is_some(),
                label.unwrap_or_else(|| display_name(&part.name)),
            )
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

struct CalloutInstance {
    name: String,
    path: String,
    label_definition: Option<u64>,
    mark: Mark,
}

enum CalloutGrouping {
    None,
    Explicit,
    ByName,
}

struct CalloutGroup<'a> {
    key: Option<(&'a str, Option<u64>)>,
    representative: &'a Mark,
    count: usize,
    missed: Vec<&'a str>,
}

/// 合并组指向拾取命中、标注 ID 最小的一件，与焦点顺序无关。
fn callout_marks(
    instances: &[CalloutInstance],
    grouping: CalloutGrouping,
    blocked_by: &dyn Fn(&str) -> Option<String>,
) -> (Vec<Mark>, Vec<Finding>) {
    let mut groups: Vec<CalloutGroup<'_>> = Vec::new();
    for CalloutInstance {
        name,
        path,
        label_definition,
        mark,
    } in instances
    {
        let key = match grouping {
            CalloutGrouping::None => None,
            CalloutGrouping::Explicit => label_definition.map(|id| (name.as_str(), Some(id))),
            CalloutGrouping::ByName => Some((name.as_str(), None)),
        };
        let missed = if mark.anchored {
            vec![]
        } else {
            vec![path.as_str()]
        };
        if let Some(group) = key.and_then(|key| groups.iter_mut().find(|g| g.key == Some(key))) {
            group.count += 1;
            group.missed.extend(missed);
            let kept = group.representative;
            if (mark.anchored, Reverse(&mark.id)) > (kept.anchored, Reverse(&kept.id)) {
                group.representative = mark;
            }
        } else {
            groups.push(CalloutGroup {
                key,
                representative: mark,
                count: 1,
                missed,
            });
        }
    }
    let mut findings = Vec::new();
    let marks = groups
        .into_iter()
        .map(|CalloutGroup { key, representative: kept, count, missed }| {
            if !missed.is_empty() {
                let blockers: Vec<String> = missed
                    .iter()
                    .filter_map(|path| blocked_by(path))
                    .collect();
                let blocked = if blockers.is_empty() {
                    String::new()
                } else {
                    format!("，挡在前面的是 {}", blockers.join("；"))
                };
                let (message, actual) = if count == 1 {
                    (
                        format!("焦点件被遮挡或未命中{blocked}，请隐藏遮挡件或换视角后重出"),
                        None,
                    )
                } else {
                    (
                        format!(
                            "同名焦点件 {count} 件中有 {} 件被遮挡或未命中{blocked}，请核对标注位置",
                            missed.len()
                        ),
                        Some(missed.join("、")),
                    )
                };
                findings.push(Finding {
                    id: format!("render:{}", kept.id),
                    severity: Severity::Review,
                    page_id: None,
                    target: FieldRef::Callout {
                        id: kept.id.clone(),
                    },
                    message,
                    expected: None,
                    actual,
                    sources: Vec::new(),
                });
            }
            let mut mark = kept.clone();
            if count > 1 {
                let label = match grouping {
                    CalloutGrouping::Explicit => &kept.text,
                    _ => key.map(|(name, _)| name).unwrap_or(&kept.text),
                };
                mark.text = format!("{label} ×{count}");
            }
            mark
        })
        .collect();
    (marks, findings)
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

fn nonzero(v: Vec3) -> bool {
    let length = norm(v);
    length.is_finite() && length > 1e-9
}

/// 解析出实际用到的单位方向和距离。方向不给时从参照件包围盒中心指向焦点件包围盒中心，以后可改填
/// 由孔轴、配合轴算出的装配方向；距离不给时取焦点件中最大的包围盒对角线长。
fn resolve_explode(
    explode: &Explode,
    focus: &[Part],
    context: &[Part],
) -> Result<Explode, RenderError> {
    let union = |parts: &[Part]| parts.iter().map(|part| part.bounds).reduce(Bounds::union);
    let direction = match (explode.direction, union(focus), union(context)) {
        (Some(direction), _, _) => direction,
        (None, Some(focus), Some(context)) => sub(focus.center(), context.center()),
        _ => {
            return Err(RenderError::Invalid(
                "爆炸图不给方向时需要参照件".to_owned(),
            ));
        }
    };
    if !nonzero(direction) {
        return Err(RenderError::Invalid(
            "焦点件与参照件的包围盒中心重合，请给出爆炸方向".to_owned(),
        ));
    }
    let distance = explode.distance.unwrap_or_else(|| {
        focus
            .iter()
            .map(|part| part.bounds.diag())
            .fold(0.0, f64::max)
    });
    Ok(Explode {
        direction: Some(scale(direction, 1.0 / norm(direction))),
        distance: Some(distance),
    })
}

/// 爆炸图要单独移动的焦点件：同一路径只移一次；焦点件里已有它的上级时不移，上级会带着它走。
/// 路径按段比较，`2/1` 不是 `2/16` 的上级。
fn movable(focus: &[Part]) -> Vec<&Part> {
    let mut roots: Vec<&Part> = Vec::new();
    for part in focus {
        let under_another = focus
            .iter()
            .any(|other| other.path.len() < part.path.len() && part.path.starts_with(&other.path));
        if !under_another && !roots.iter().any(|root| root.path == part.path) {
            roots.push(part);
        }
    }
    roots
}

/// 解析后的爆炸参数对应的平移量。
fn offset_of(explode: Explode) -> Vec3 {
    scale(
        explode.direction.unwrap_or_default(),
        explode.distance.unwrap_or_default(),
    )
}

fn same_place(a: Bounds, b: Bounds) -> bool {
    let tolerance = RESTORE_TOLERANCE * (1.0 + b.diag());
    (0..3).all(|i| {
        (a.min[i] - b.min[i]).abs() <= tolerance && (a.max[i] - b.max[i]).abs() <= tolerance
    })
}

/// 包围盒在画面向右、向上两个方向上投影的半宽和半高。
fn half_extent(bounds: Bounds, right: Vec3, up: Vec3) -> (f64, f64) {
    let center = bounds.center();
    bounds
        .corners()
        .iter()
        .fold((0.0_f64, 0.0_f64), |(width, height), &corner| {
            let offset = sub(corner, center);
            (
                width.max(dot(offset, right).abs()),
                height.max(dot(offset, up).abs()),
            )
        })
}

/// 出图自检，不阻断出图：截图是不是空帧或纯色帧，焦点件可见部分占画面多少。
fn self_check(request: &ViewRequest, shot: &Shot, size: [u32; 2]) -> Vec<Finding> {
    let mut findings = Vec::new();
    let blank = match content_share(&shot.png) {
        Ok(share) => {
            (share < MIN_CONTENT_SHARE).then_some("截图几乎是纯色，模型可能没有画出来，请核对")
        }
        Err(_) => Some("截图无法解码，请核对图片"),
    };
    if let Some(message) = blank {
        findings.push(panel_finding(&request.view_id, "blank", message));
    }
    // 整机图里焦点件本来就小；全被挡住时已有逐个焦点件的待核项。
    if request.purpose != ViewPurpose::Overview && shot.sights.iter().any(|s| s.seen > 0) {
        let share = focus_share(shot, size);
        if share < MIN_FOCUS_SHARE {
            findings.push(panel_finding(
                &request.view_id,
                "focus-share",
                &format!(
                    "焦点件可见部分约占画面 {:.2}%，可能看不清；焦点件分散在几处时，把图位分格逐处放大",
                    share * 100.0
                ),
            ));
        }
    }
    findings
}

/// 截图里算作内容的像素占比：与所在行最左、最右两个像素都有明显色差的像素。背景是纯色
/// 或上下渐变时，空帧和纯色帧接近 0。
fn content_share(png: &[u8]) -> Result<f64, png::DecodingError> {
    let mut decoder = png::Decoder::new(Cursor::new(png));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or_default()];
    let info = reader.next_frame(&mut buf)?;
    let samples = info.color_type.samples();
    let channels = samples.min(3);
    let (width, height) = (info.width as usize, info.height as usize);
    let delta = |a: &[u8], b: &[u8]| -> u32 {
        a.iter()
            .zip(b)
            .map(|(&x, &y)| u32::from(x.abs_diff(y)))
            .sum()
    };
    let mut content = 0_usize;
    for row in buf.chunks_exact(info.line_size).take(height) {
        let pixels: Vec<&[u8]> = row
            .chunks_exact(samples)
            .take(width)
            .map(|pixel| &pixel[..channels])
            .collect();
        let (Some(&left), Some(&right)) = (pixels.first(), pixels.last()) else {
            continue;
        };
        content += pixels
            .iter()
            .filter(|&&pixel| {
                delta(pixel, left) > CONTENT_DELTA && delta(pixel, right) > CONTENT_DELTA
            })
            .count();
    }
    Ok(content as f64 / (width * height).max(1) as f64)
}

/// 焦点件可见部分占画面的比例：各焦点件投影矩形落在画面内的面积，乘以射线看到它的比例。
fn focus_share(shot: &Shot, [width, height]: [u32; 2]) -> f64 {
    let orbit = shot.orbit;
    let (right, up) = (orbit.right(), orbit.up());
    let scale = orbit.pixels_per_unit(height);
    let (w, h) = (f64::from(width), f64::from(height));
    let visible: f64 = shot
        .focus
        .iter()
        .zip(&shot.sights)
        .map(|(part, sight)| {
            let [x, y] = orbit.project(part.bounds.center(), width, height);
            let (half_width, half_height) = half_extent(part.bounds, right, up);
            let (dx, dy) = (half_width * scale, half_height * scale);
            let across = ((x + dx).min(w) - (x - dx).max(0.0)).max(0.0);
            let down = ((y + dy).min(h) - (y - dy).max(0.0)).max(0.0);
            across * down * sight.seen as f64 / RAYS_PER_FOCUS as f64
        })
        .sum();
    visible / (w * h)
}

/// 一条射线由近到远的命中里，第一个在当前显示状态下可见的；被剖掉一侧的命中不算。
fn visible_hits(
    entry: &Value,
    hidden: &[Vec<u64>],
    shown: Option<&[Vec<u64>]>,
    cut: Option<Cut>,
) -> Result<Vec<Hit>, RenderError> {
    let items = match entry {
        Value::Null => return Ok(Vec::new()),
        Value::Array(items) => items,
        _ => {
            return Err(RenderError::Protocol(
                "view.pick 的命中格式无法识别".to_owned(),
            ));
        }
    };
    let mut hits = Vec::with_capacity(items.len());
    for item in items {
        let point = item
            .get("point")
            .and_then(Value::as_array)
            .and_then(|values| match values.as_slice() {
                [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
                _ => None,
            })
            .ok_or_else(|| RenderError::Protocol("view.pick 的命中缺少坐标".to_owned()))?;
        let path = match item.get("occurrence") {
            None | Some(Value::Null) => Vec::new(),
            Some(value) => serde_json::from_value::<Vec<u64>>(value.clone())
                .map_err(|_| RenderError::Protocol("view.pick 的实例路径不完整".into()))?,
        };
        let is_hidden = hidden.iter().any(|prefix| path.starts_with(prefix));
        let outside =
            shown.is_some_and(|shown| !shown.iter().any(|prefix| path.starts_with(prefix)));
        let cut_away = cut.is_some_and(|cut| cut.removes(point));
        if !is_hidden && !outside && !cut_away {
            hits.push(Hit { point, path });
        }
    }
    Ok(hits)
}

#[cfg(test)]
fn first_visible(
    entry: &Value,
    hidden: &[Vec<u64>],
    shown: Option<&[Vec<u64>]>,
    cut: Option<Cut>,
) -> Result<Option<Hit>, RenderError> {
    Ok(visible_hits(entry, hidden, shown, cut)?.into_iter().next())
}

/// 焦点件较多时按等步长抽取代表子集探测视角，其余的只在胜出视角上做精确 B-Rep 拾取。
fn probe_sample(focus: &[usize], max: usize) -> Vec<usize> {
    if focus.len() <= max {
        return focus.to_vec();
    }
    let last = focus.len() - 1;
    (0..max).map(|i| focus[i * last / (max - 1)]).collect()
}

/// 焦点件被遮挡时依次尝试的备选视角：先翻到对面（如腔体开口侧），局部视图再试两侧的陡视角和其余方位。
fn fallback_orbits(
    orbit: Orbit,
    isolated_bounds: Option<Bounds>,
    aspect: f64,
    fill: f64,
) -> Vec<Orbit> {
    let mut out = vec![orbit.flipped()];
    if let Some(bounds) = isolated_bounds {
        // 开口可能在任一侧；限定观察侧时只有同侧的那个会被采用。
        let steep = STEEP_PITCH.copysign(orbit.pitch);
        for (yaw, pitch) in [
            (orbit.yaw + std::f64::consts::PI, -steep),
            (orbit.yaw, steep),
        ] {
            out.push(Orbit::framing(bounds, yaw, pitch, aspect, fill));
        }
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
        assert_eq!(local.len(), 7);
        assert_eq!(local[0], base.flipped());
        assert_eq!(
            [local[1].pitch, local[2].pitch],
            [-STEEP_PITCH, STEEP_PITCH]
        );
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
    fn inspect_clearance_uses_timeout_below_mcp_transport_limit() -> Result<(), RenderError> {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
        struct Shared(std::sync::Arc<std::sync::Mutex<Option<Duration>>>);
        impl Link for Shared {
            fn tool(
                &mut self,
                name: &str,
                arguments: Value,
                timeout: Duration,
            ) -> Result<Value, RenderError> {
                assert_eq!(name, "call_command");
                assert_eq!(arguments["id"], "inspect.clearance");
                *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(timeout);
                Ok(json!({ "pairs": [] }))
            }
            fn is_broken(&self) -> bool {
                false
            }
            fn mark_broken(&mut self) {}
        }
        let mut renderer = Renderer {
            session: Box::new(Shared(std::sync::Arc::clone(&seen))),
            version: "test".into(),
            work_dir: PathBuf::new(),
            shots: 0,
        };
        renderer.inspect_clearance(json!({ "bodies": ["A"], "against": ["B"] }))?;
        let used = *seen.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(used, Some(INSPECTION_TIMEOUT));
        assert!(INSPECTION_TIMEOUT < Duration::from_secs(30));
        Ok(())
    }

    #[test]
    fn only_annotated_requests_need_enough_height_for_one_callout() {
        let mut order = request(None, None);
        order.rect.cy = plan::BOX_HEIGHT - 1;
        assert!(matches!(
            order.check(),
            Err(RenderError::Invalid(reason)) if reason.contains("图位太矮")
        ));
        order.rect.cy = plan::BOX_HEIGHT;
        assert!(order.check().is_ok());
        order.rect.cy = 190_500;
        order.purpose = ViewPurpose::Overview;
        order.focus.clear();
        order.context.clear();
        assert!(order.check().is_ok());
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
        let hit = first_visible(&entry, &hidden, Some(&shown), None)?;
        assert_eq!(hit.map(|hit| hit.path), Some(vec![2, 6]));
        let hit = first_visible(&entry, &hidden, None, None)?;
        assert_eq!(hit.map(|hit| hit.path), Some(vec![2, 7, 1]));
        assert!(first_visible(&Value::Null, &hidden, None, None)?.is_none());
        // 剖掉 z > 3 的一侧：z 为 5 的命中不算，取 z 为 1 的。
        let cut = Cut::new(&SectionPlane {
            origin: [0.0, 0.0, 3.0],
            normal: [0.0, 0.0, 2.0],
        });
        let hit = first_visible(&entry, &[], None, Some(cut))?;
        assert_eq!(hit.map(|hit| hit.path), Some(vec![2, 6]));
        Ok(())
    }

    #[test]
    fn shared_appearance_needs_same_definition_at_another_visible_path() {
        let a = PlacedDefinition {
            id: 3,
            path: vec![2, 4],
            bounds: None,
        };
        let b = PlacedDefinition {
            id: 3,
            path: vec![2, 5],
            bounds: None,
        };
        let c = PlacedDefinition {
            id: 6,
            path: vec![2, 6],
            bounds: None,
        };
        let reference = [Part {
            path: vec![2],
            name: "参照组件".into(),
            bounds: Bounds {
                min: [0.; 3],
                max: [1.; 3],
            },
            definitions: vec![a, b, c],
        }];
        let shared = |hidden: &[Vec<u64>], own: &[&[u64]]| {
            shared_outside_focus(
                3,
                &definitions_by_id(&reference, hidden),
                &own.iter().copied().collect(),
            )
        };
        assert!(shared(&[], &[&[2, 4]]));
        assert!(!shared(&[vec![2, 5]], &[&[2, 4]]));
        assert!(!shared(&[], &[&[2, 4], &[2, 5]]));
    }

    #[test]
    fn probe_sample_caps_and_spans_endpoints() {
        let focus: Vec<usize> = (0..20).collect();
        let sampled = probe_sample(&focus, 6);
        assert_eq!(sampled.len(), 6);
        assert_eq!((sampled[0], sampled[5]), (0, 19));
        assert_eq!(probe_sample(&focus[..4], 6).len(), 4);
    }

    mod fake {
        //! 脚本化的假会话：记下调用顺序，按实例路径保存平移量和刚性组状态，检查点可还原。

        use std::collections::HashMap;
        use std::error::Error;
        use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

        use super::*;

        pub type TestResult = Result<(), Box<dyn Error>>;

        pub const FOCUS: [u64; 2] = [1, 2];
        pub const CONTEXT: [u64; 2] = [1, 3];
        /// 焦点件下面的子实例。
        pub const CHILD: [u64; 3] = [1, 2, 5];
        /// 悬在焦点件正上方 z 为 100 到 102 处的盖板。
        pub const COVER: [u64; 2] = [1, 4];
        /// 一排相隔很远的同名件 `1/100` 起，件数超过一次拾取的上限。
        pub const SPREAD_FROM: u64 = 100;
        pub const SPREAD_COUNT: u64 = 50;
        /// 整机图取景给出的目标和距离。
        pub const FIT_TARGET: Vec3 = [0.0, 0.0, -10.0];
        pub const FIT_DISTANCE: f64 = 400.0;

        #[derive(Default)]
        pub struct World {
            pub calls: Vec<String>,
            pub colors: Vec<Value>,
            pub cleared_colors: Vec<Value>,
            pub offsets: HashMap<Vec<u64>, Vec3>,
            pub moves: Vec<Vec3>,
            pub locked: bool,
            pub saved: Option<(HashMap<Vec<u64>, Vec3>, bool)>,
            pub sectioned: bool,
            pub rays: Vec<Value>,
            /// 每次 `view.pick` 的射线条数。
            pub picks: Vec<usize>,
        }

        impl World {
            pub fn locked() -> Arc<Mutex<Self>> {
                Arc::new(Mutex::new(Self {
                    locked: true,
                    ..Self::default()
                }))
            }

            pub fn restored(&self) -> bool {
                self.locked && self.offsets.values().all(|offset| *offset == [0.0; 3])
            }

            pub fn index(&self, call: &str) -> Option<usize> {
                self.calls.iter().position(|c| c == call)
            }
        }

        pub fn see(world: &Arc<Mutex<World>>) -> MutexGuard<'_, World> {
            world.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// 模拟 SolidCraft 不报错却没做到位的回复。
        #[derive(Default, Clone, Copy)]
        pub struct Quirks {
            /// 还原检查点时不撤回移动。
            pub keep_moves: bool,
            /// 还原检查点时不恢复刚性组。
            pub keep_unlocked: bool,
            /// 还原检查点回 `restored: false`，什么都不撤回。
            pub refuse_restore: bool,
            /// 只有清除剖切失败。
            pub fail_clear: bool,
            /// 移动时回 `reverted: true`，零件留在原处。
            pub revert_moves: bool,
            /// 移动时照常回复，零件却没动。
            pub stuck: bool,
        }

        pub struct Fake {
            pub world: Arc<Mutex<World>>,
            pub broken: bool,
            /// 这个命令或工具一律失败。
            pub fail: Option<&'static str>,
            pub quirks: Quirks,
            pub png: Vec<u8>,
            /// 按射线给出由近到远的命中。
            pub pick: fn(&Value) -> Value,
            /// 所有实体都归到同一个组件定义，模拟共享定义的多个实例。
            pub shared_component: Option<u64>,
            /// 组件定义编号、直属实体名和面数。
            pub bodies: Vec<(u64, &'static str, u64)>,
        }

        impl Fake {
            pub fn new(world: &Arc<Mutex<World>>, png: Vec<u8>, pick: fn(&Value) -> Value) -> Self {
                Self {
                    world: Arc::clone(world),
                    broken: false,
                    fail: None,
                    quirks: Quirks::default(),
                    png,
                    pick,
                    shared_component: None,
                    bodies: Vec::new(),
                }
            }

            pub fn renderer(self, work_dir: &Path) -> Renderer {
                Renderer {
                    session: Box::new(self),
                    version: "test".to_owned(),
                    work_dir: work_dir.to_path_buf(),
                    shots: 0,
                }
            }
        }

        fn spread_center(index: u64) -> Vec3 {
            [1000.0 * index as f64, 0.0, 5.0]
        }

        fn base(path: &[u64]) -> Bounds {
            if let &[1, index] = path
                && index >= SPREAD_FROM
            {
                let [x, y, _] = spread_center(index - SPREAD_FROM);
                Bounds {
                    min: [x - 5.0, y - 5.0, 0.0],
                    max: [x + 5.0, y + 5.0, 10.0],
                }
            } else if path == FOCUS {
                Bounds {
                    min: [-5.0, -5.0, 0.0],
                    max: [5.0, 5.0, 10.0],
                }
            } else if path == CHILD {
                Bounds {
                    min: [-1.0, -1.0, 2.0],
                    max: [1.0, 1.0, 4.0],
                }
            } else if path == COVER {
                Bounds {
                    min: [-20.0, -20.0, 100.0],
                    max: [20.0, 20.0, 102.0],
                }
            } else {
                Bounds {
                    min: [-50.0, -50.0, -20.0],
                    max: [50.0, 50.0, 0.0],
                }
            }
        }

        fn vec3(value: &Value) -> Vec3 {
            std::array::from_fn(|i| value[i].as_f64().unwrap_or_default())
        }

        impl Link for Fake {
            fn tool(
                &mut self,
                name: &str,
                arguments: Value,
                _timeout: Duration,
            ) -> Result<Value, RenderError> {
                let (id, params) = if name == "call_command" {
                    let id = arguments["id"].as_str().unwrap_or_default().to_owned();
                    (id, arguments["params"].clone())
                } else {
                    (name.to_owned(), arguments)
                };
                let mut world = see(&self.world);
                world.calls.push(id.clone());
                let refuse = |message: &str| RenderError::Command {
                    name: name.to_owned(),
                    message: message.to_owned(),
                };
                if self.fail == Some(id.as_str()) {
                    return Err(refuse("模拟故障"));
                }
                let path: Vec<u64> = params["path"]
                    .as_array()
                    .map(|steps| steps.iter().filter_map(Value::as_u64).collect())
                    .unwrap_or_default();
                Ok(match id.as_str() {
                    "occurrence.properties" => {
                        // 移动上级时下面的实例一起平移：累加自身和各级上级的位移。
                        let offset = world
                            .offsets
                            .iter()
                            .filter(|(moved, _)| path.starts_with(moved))
                            .fold([0.0; 3], |sum, (_, offset)| add(sum, *offset));
                        let bounds = base(&path).shifted(offset);
                        let name = match path.as_slice() {
                            [1, id] if *id >= SPREAD_FROM => format!("件:{id}"),
                            _ => "件:1".to_owned(),
                        };
                        let component = self
                            .shared_component
                            .unwrap_or_else(|| params["occurrence"].as_u64().unwrap_or_default());
                        json!({ "name": name, "bodies": [{ "component": component, "path": path, "bbox": { "min": bounds.min, "max": bounds.max } }] })
                    }
                    "appearance.assign" => {
                        if params["color"].is_null() {
                            world.cleared_colors.push(params);
                        } else {
                            world.colors.push(params);
                        }
                        json!({})
                    }
                    "component.list" => {
                        let components: Vec<Value> = self
                            .bodies
                            .iter()
                            .map(|(id, name, _)| json!({ "id": id, "bodies": [name] }))
                            .collect();
                        json!({ "components": components })
                    }
                    "inspect.measure" => {
                        let asked = params["bodies"].as_array().cloned().unwrap_or_default();
                        let measured: Vec<Value> = self
                            .bodies
                            .iter()
                            .filter(|(_, name, _)| asked.contains(&json!(name)))
                            .map(|(_, name, faces)| json!({ "name": name, "kernel": { "faces": faces } }))
                            .collect();
                        json!({ "bodies": measured })
                    }
                    "model.faces" => {
                        let count = self
                            .bodies
                            .iter()
                            .find(|(_, name, _)| params["body"] == *name)
                            .map_or(0, |(.., count)| *count);
                        let faces: Vec<Value> = (0..count)
                            .map(|index| json!({ "name": "F1:face:0", "point": [index, 0, 0] }))
                            .collect();
                        json!({ "faces": faces })
                    }
                    "edit.checkpoint" => {
                        world.saved = Some((world.offsets.clone(), world.locked));
                        json!({ "checkpoint": 7 })
                    }
                    "edit.restore_checkpoint" => {
                        let quirks = self.quirks;
                        if quirks.refuse_restore {
                            return Ok(json!({ "checkpoint": 7, "restored": false }));
                        }
                        if let Some((offsets, locked)) = world.saved.clone() {
                            if !quirks.keep_moves {
                                world.offsets = offsets;
                            }
                            if !quirks.keep_unlocked {
                                world.locked = locked;
                            }
                        }
                        json!({ "checkpoint": 7, "restored": true })
                    }
                    "joint.list" => {
                        if world.locked {
                            json!({ "joints": [], "rigid_groups":[{ "id": 9, "name": "装配", "component": 4, "members": 3 }] })
                        } else {
                            json!({ "joints": [] })
                        }
                    }
                    "component.unlock" => {
                        world.locked = false;
                        json!({ "component": 4, "joints": [], "rigid_group": 9 })
                    }
                    "occurrence.move" => {
                        if world.locked && path.len() > 1 {
                            return Err(refuse("held in 装配 by a rigid group"));
                        }
                        let translate = vec3(&params["translate"]);
                        world.moves.push(translate);
                        if self.quirks.revert_moves {
                            return Ok(
                                json!({ "occurrence": 2, "pending": false, "reverted": true }),
                            );
                        }
                        if !self.quirks.stuck {
                            let offset = world.offsets.entry(path).or_insert([0.0; 3]);
                            *offset = add(*offset, translate);
                        }
                        json!({ "occurrence": 2, "pending": false })
                    }
                    "inspect.section" => {
                        let clear = params.get("clear").is_some();
                        if clear && self.quirks.fail_clear {
                            return Err(refuse("模拟清除失败"));
                        }
                        world.sectioned = !clear;
                        json!({ "planes": [] })
                    }
                    "view.pick" => {
                        let rays = params["rays"].as_array().cloned().unwrap_or_default();
                        let hits: Vec<Value> = rays.iter().map(self.pick).collect();
                        world.picks.push(rays.len());
                        world.rays = rays;
                        json!({ "frame": "rays", "hits": hits })
                    }
                    "render.camera.fit" => json!({ "camera": {
                        "target": FIT_TARGET, "yaw": 0.6, "pitch": 0.55, "distance": FIT_DISTANCE
                    } }),
                    "screenshot" => {
                        let target = params["path"].as_str().unwrap_or_default();
                        fs::write(target, &self.png)?;
                        json!({ "renderer": "cpu" })
                    }
                    _ => json!({}),
                })
            }

            fn is_broken(&self) -> bool {
                self.broken
            }

            fn mark_broken(&mut self) {
                self.broken = true;
            }
        }

        /// 每条射线都先碰到焦点件。
        pub fn focus_first(_ray: &Value) -> Value {
            json!([{ "point": [0.0, 0.0, 5.0], "occurrence": FOCUS }])
        }

        /// 每条射线都先碰到焦点件下面的子实例，算作上下两级各自的命中。
        pub fn child_first(_ray: &Value) -> Value {
            json!([{ "point": [0.0, 0.0, 4.0], "occurrence": CHILD }])
        }

        /// 每条射线命中离它最近的那一件排开的同名件。
        pub fn nearest_spread(ray: &Value) -> Value {
            let (origin, dir) = (vec3(&ray["origin"]), vec3(&ray["dir"]));
            let miss = |index: &u64| {
                let to = sub(spread_center(*index), origin);
                norm(sub(to, scale(dir, dot(to, dir))))
            };
            let index = (0..SPREAD_COUNT)
                .min_by(|a, b| miss(a).total_cmp(&miss(b)))
                .unwrap_or_default();
            json!([{ "point": spread_center(index), "occurrence": [1, SPREAD_FROM + index] }])
        }

        /// 参照件在 z 为 8 处挡在焦点件前面，焦点件在 z 为 2 处。
        pub fn context_in_front(_ray: &Value) -> Value {
            json!([
                { "point": [0.0, 0.0, 8.0], "occurrence": CONTEXT },
                { "point": [0.0, 0.0, 2.0], "occurrence": FOCUS }
            ])
        }

        /// 焦点件在深腔里，只有从 -Z 侧近乎正对着看才不被腔壁挡住。
        pub fn deep_cavity(ray: &Value) -> Value {
            if vec3(&ray["dir"])[2] > 0.97 {
                focus_first(ray)
            } else {
                context_in_front(ray)
            }
        }

        /// 射线到达高度 `z` 处的点。
        fn at_height(ray: &Value, z: f64) -> Vec3 {
            let (origin, dir) = (vec3(&ray["origin"]), vec3(&ray["dir"]));
            add(origin, scale(dir, (z - origin[2]) / dir[2]))
        }

        /// 俯视时射线落在焦点件顶面上它所在的位置。
        pub fn focus_top(ray: &Value) -> Value {
            json!([{ "point": at_height(ray, 10.0), "occurrence": FOCUS }])
        }

        /// 盖板挡在焦点件上方；射线起点低于盖板时碰不到它。
        pub fn cover_above(ray: &Value) -> Value {
            let focus = json!({ "point": at_height(ray, 10.0), "occurrence": FOCUS });
            if vec3(&ray["origin"])[2] > 102.0 {
                json!([{ "point": at_height(ray, 102.0), "occurrence": COVER }, focus])
            } else {
                json!([focus])
            }
        }

        /// 竖直渐变的背景，`model` 时中间画一块橙色。尺寸与 `request` 的面板出图尺寸一致。
        pub fn png(model: bool) -> Result<Vec<u8>, png::EncodingError> {
            let (width, height) = (128_u32, 96_u32);
            let mut data = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let inside = model && (34..94).contains(&x) && (28..68).contains(&y);
                    let shade = u8::try_from(180 + y / 2).unwrap_or(u8::MAX);
                    data.extend(if inside {
                        [232, 89, 12]
                    } else {
                        [shade, shade, shade]
                    });
                }
            }
            let mut out = Vec::new();
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&data)?;
            writer.finish()?;
            Ok(out)
        }

        pub fn request(explode: Option<Explode>, section: Option<SectionPlane>) -> ViewRequest {
            ViewRequest {
                view_id: "Panel_T_0".to_owned(),
                callout_prefix: "Callout_T_0_".to_owned(),
                purpose: ViewPurpose::LocalAssembly,
                style: None,
                direction: None,
                focus: vec![crate::FocusTarget {
                    occurrence: "1/2".to_owned(),
                    label: None,
                }],
                context: vec!["1/3".to_owned()],
                hidden: Vec::new(),
                side: Side::Front,
                intent: "测试".to_owned(),
                rect: Rect {
                    x: 0,
                    y: 0,
                    cx: 609_600,
                    cy: 457_200,
                },
                explode,
                section,
                view_direction: None,
                framing: None,
            }
        }
    }

    use fake::{
        CHILD, CONTEXT, FIT_DISTANCE, FIT_TARGET, FOCUS, Fake, Quirks, SPREAD_COUNT, SPREAD_FROM,
        TestResult, World, child_first, context_in_front, cover_above, deep_cavity, focus_first,
        focus_top, nearest_spread, png, request, see,
    };

    const AUTO: Explode = Explode {
        direction: None,
        distance: None,
    };

    /// 从斜上方看过去的观察方向，故意不是单位向量。
    const LOOK: Vec3 = [1.0, -2.0, -1.0];

    fn unit(v: Vec3) -> Vec3 {
        scale(v, 1.0 / norm(v))
    }

    fn recipe_camera(view: &RenderedView) -> Result<sop_model::Camera, Box<dyn std::error::Error>> {
        let ViewSource::Cad { recipe } = &view.view.source else {
            return Err("应带 CAD 配方".into());
        };
        Ok(recipe.camera.clone())
    }

    /// 出图结果，以及假会话收到的命令和拾取射线。
    type Rendered = (RenderedView, Vec<String>, Vec<Value>);

    fn render_with(
        pick: fn(&Value) -> Value,
        request: &ViewRequest,
    ) -> Result<Rendered, Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut renderer = Fake::new(&world, png(true)?, pick).renderer(dir.path());
        let view = renderer.render(request)?;
        let world = see(&world);
        Ok((view, world.calls.clone(), world.rays.clone()))
    }

    #[test]
    fn numbered_export_does_not_change_workbook_frames_or_evidence() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let clean = png(true)?;
        let mut renderer = Fake::new(&world, clean.clone(), focus_first).renderer(dir.path());
        let mut req = request(None, None);
        req.style = Some(RenderStyle::AccentModel);
        req.focus[0].label = Some("1:第85行 螺钉".into());
        req.view_direction = Some(LOOK);
        req.framing = Some(sop_model::Framing {
            target: [0., 0., 5.],
            distance: 50.,
        });
        assert!(renderer.render_numbered(&req, false, &[]).is_err());
        assert!(renderer.render_numbered(&req, false, &[0]).is_err());
        let numbered = renderer.render_numbered(&req, false, &[85])?;
        let workbook = renderer.render(&req)?;
        assert!(numbered.png != clean);
        assert!(workbook.png == clean);
        assert_eq!(numbered.view.anchors, workbook.view.anchors);
        assert_eq!(numbered.callouts, workbook.callouts);
        assert_eq!(numbered.callouts[0].text, "第85行 螺钉");
        assert_eq!(
            numbered.metrics.content_share,
            workbook.metrics.content_share
        );
        assert_eq!(numbered.metrics.focus_share, workbook.metrics.focus_share);
        assert!(renderer.render_on_requested_side(&req)?.png == clean);
        Ok(())
    }

    #[test]
    fn numbered_export_skips_unverified_tips_and_cannot_hide_a_blank_frame() -> TestResult {
        let dir = tempfile::tempdir()?;
        let mut req = request(None, None);
        req.view_direction = Some(LOOK);
        let original = png(true)?;
        let world = World::locked();
        let mut renderer =
            Fake::new(&world, original.clone(), context_in_front).renderer(dir.path());
        let blocked = renderer.render_numbered(&req, true, &[19])?;
        assert_eq!(blocked.metrics.visible_focus, 0);
        assert!(blocked.view.anchors.is_empty());
        assert!(blocked.png == original);
        assert!(blocked.callouts[0].anchor_id.is_none());
        let world = World::locked();
        let mut renderer = Fake::new(&world, png(false)?, focus_first).renderer(dir.path());
        let blank = renderer.render_numbered(&req, true, &[19])?;
        assert!(blank.findings.iter().any(|f| f.id.ends_with(":blank")));
        assert_eq!(blank.metrics.content_share, 0.);
        Ok(())
    }

    #[test]
    fn later_exact_surface_precedes_a_child_hit_in_the_same_view() -> TestResult {
        fn child_at_center(ray: &Value) -> Value {
            let origin = &ray["origin"];
            if (0..2).all(|axis| {
                origin[axis]
                    .as_f64()
                    .is_some_and(|value| value.abs() < 1e-7)
            }) {
                child_first(ray)
            } else {
                focus_first(ray)
            }
        }
        let mut req = request(None, None);
        req.direction = Some(sop_model::ViewDirection::Top);
        req.context.clear();
        let (view, _, rays) = render_with(child_at_center, &req)?;
        assert_eq!(
            child_at_center(rays.first().ok_or("缺少中心射线")?)[0]["occurrence"],
            json!(CHILD)
        );
        assert_eq!(view.view.anchors[0].occurrence_path.as_deref(), Some("1/2"));
        let (only_child, _, _) = render_with(child_first, &req)?;
        assert_eq!(
            only_child.view.anchors[0].occurrence_path.as_deref(),
            Some("1/2/5")
        );
        Ok(())
    }

    #[test]
    fn local_assembly_groups_explicit_labels_but_per_hole_keeps_them() -> TestResult {
        let mut order = request(None, None);
        order.context.clear();
        order.focus = (0..2)
            .map(|index| crate::FocusTarget {
                occurrence: format!("1/{}", SPREAD_FROM + index),
                label: Some("M4×12螺钉".into()),
            })
            .collect();
        order.purpose = ViewPurpose::LocalAssembly;
        let (distinct, _, _) = render_with(nearest_spread, &order)?;
        assert_eq!(distinct.callouts.len(), 2, "同名但不同组件不能合并");
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut fake = Fake::new(&world, png(true)?, nearest_spread);
        fake.shared_component = Some(10);
        let mut renderer = fake.renderer(dir.path());
        let assembly = renderer.render(&order)?;
        assert_eq!(assembly.view.anchors.len(), 2);
        assert_eq!(assembly.callouts.len(), 1);
        assert_eq!(assembly.callouts[0].text, "M4×12螺钉 ×2");

        order.purpose = ViewPurpose::PerHole;
        let per_hole = renderer.render(&order)?;
        assert_eq!(per_hole.view.anchors, assembly.view.anchors);
        assert_eq!(per_hole.callouts.len(), 2);
        assert!(per_hole.callouts.iter().all(|c| c.text == "M4×12螺钉"));
        order.purpose = ViewPurpose::LocalAssembly;
        order.style = Some(RenderStyle::AccentModel);
        for target in &mut order.focus {
            target.label = Some("1:".into());
        }
        assert_eq!(renderer.render(&order)?.callouts.len(), 2, "空标签不能合并");
        Ok(())
    }

    #[test]
    fn many_focus_parts_pick_in_batches_and_share_one_callout() -> TestResult {
        let mut many = request(None, None);
        many.purpose = ViewPurpose::Foolproof;
        many.context.clear();
        many.focus = (0..SPREAD_COUNT)
            .map(|index| crate::FocusTarget {
                occurrence: format!("1/{}", SPREAD_FROM + index),
                label: Some("谐振柱".to_owned()),
            })
            .collect();
        let mut chosen = None;
        for reversed in [false, true] {
            if reversed {
                many.focus.reverse();
            }
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut renderer = Fake::new(&world, png(true)?, nearest_spread).renderer(dir.path());
            let view = renderer.render(&many)?;
            let state = see(&world);
            let picks = &state.picks;
            assert_eq!(state.colors.len(), 1, "同类零件应保持一组白模色");
            assert_eq!(state.colors[0]["color"], WHITE_MODEL);
            assert_eq!(
                state.colors[0]["components"].as_array().map(Vec::len),
                Some(many.focus.len())
            );
            assert!(picks.iter().all(|&rays| rays <= 1024), "{picks:?}");
            assert!(picks.ends_with(&[1000, 100]), "{picks:?}");
            assert_eq!(view.view.anchors.len(), 50);
            let [callout] = &view.callouts[..] else {
                return Err(format!("应合成一个标注：{:?}", view.callouts).into());
            };
            assert_eq!(callout.text, "谐振柱 ×50");
            let smallest = view.view.anchors.iter().map(|anchor| &anchor.id).min();
            assert_eq!(callout.anchor_id.as_ref(), smallest, "指向 ID 最小的命中件");
            assert_eq!(Some(&callout.id), smallest);
            assert!(
                !view.findings.iter().any(|f| f.message.contains("未命中")),
                "{:?}",
                view.findings
            );
            let point = chosen.get_or_insert(callout.tip);
            assert_eq!(*point, callout.tip, "焦点顺序不改变标注指向");
        }
        Ok(())
    }

    #[test]
    fn view_direction_sets_the_camera_and_skips_fallbacks() -> TestResult {
        // 参照件挡住焦点件：不给方向时会去试备选视角，给了就沿给的方向看。
        let (_, calls, _) = render_with(context_in_front, &request(None, None))?;
        assert!(calls.iter().filter(|c| *c == "view.pick").count() > 1);

        let mut chosen = request(None, None);
        chosen.view_direction = Some(LOOK);
        let (view, calls, rays) = render_with(context_in_front, &chosen)?;
        assert_eq!(
            calls.iter().filter(|c| *c == "view.pick").count(),
            1,
            "{calls:?}"
        );
        let camera = recipe_camera(&view)?;
        assert!(norm(sub(unit(sub(camera.target, camera.eye)), unit(LOOK))) < 1e-9);
        assert_eq!(camera.up, [0.0, 0.0, 1.0]);
        let ray = rays.first().ok_or("应发出拾取射线")?;
        assert!(norm(sub(vec3_of(&ray["dir"]), unit(LOOK))) < 1e-9);
        Ok(())
    }

    #[test]
    fn explicit_section_view_preserves_both_sight_line_and_framing() -> TestResult {
        for normal in [[0., 0., 1.], [0., 0., -1.]] {
            let mut view = request(
                None,
                Some(SectionPlane {
                    origin: [0., 0., 5.],
                    normal,
                }),
            );
            view.view_direction = Some(LOOK);
            let target = [5., 2., 4.];
            view.framing = Some(sop_model::Framing {
                target,
                distance: 80.,
            });
            let (rendered, calls, rays) = render_with(focus_first, &view)?;
            let camera = recipe_camera(&rendered)?;
            assert_eq!(camera.target, target);
            assert!((camera.scale - 64.).abs() < 1e-8);
            assert!(norm(sub(unit(sub(camera.target, camera.eye)), unit(LOOK))) < 1e-9);
            assert!(norm(sub(vec3_of(&rays.first().ok_or("ray")?["dir"]), unit(LOOK))) < 1e-9);
            assert_eq!(
                calls.iter().filter(|id| *id == "inspect.section").count(),
                2
            );
            assert_eq!(calls.iter().filter(|id| *id == "view.pick").count(), 1);
        }
        Ok(())
    }

    #[test]
    fn explicit_framing_rejects_invalid_requests_and_excludes_offscreen_hits() -> TestResult {
        let mut chosen = request(None, None);
        let frame = sop_model::Framing {
            target: [1000.0, 2000.0, 0.0],
            distance: 50.0,
        };
        chosen.framing = Some(frame);
        assert!(chosen.check().is_err());
        chosen.view_direction = Some([0.0, 0.0, 1e200]);
        assert!(chosen.check().is_err());
        chosen.view_direction = None;
        chosen.direction = Some(sop_model::ViewDirection::Top);
        let (view, _, _) = render_with(focus_first, &chosen)?;
        let camera = recipe_camera(&view)?;
        assert_eq!(camera.target, frame.target);
        assert_eq!(camera.scale, 40.0);
        assert!(view.view.anchors.is_empty());
        chosen.framing = Some(sop_model::Framing {
            distance: 0.0,
            ..frame
        });
        assert!(chosen.check().is_err());
        Ok(())
    }

    #[test]
    fn framing_anchors_the_first_hit_inside_the_picture() -> TestResult {
        // 画面只取焦点件右侧 x 约 2.7 到 13.3 的一块：中心射线落在画外，环上射线落在画内。
        let mut chosen = request(None, None);
        chosen.context.clear();
        chosen.direction = Some(sop_model::ViewDirection::Top);
        chosen.framing = Some(sop_model::Framing {
            target: [8.0, 0.0, 5.0],
            distance: 10.0,
        });
        let (view, _, _) = render_with(focus_top, &chosen)?;
        let [anchor] = &view.view.anchors[..] else {
            return Err(format!("应有一个画内锚点：{:?}", view.view.anchors).into());
        };
        assert!(anchor.point[0] > 2.7, "{anchor:?}");
        let camera = recipe_camera(&view)?;
        assert!(crate::projected_pixel(&camera, [128, 96], anchor.point).is_some());
        assert!(!view.findings.iter().any(|f| f.message.contains("未命中")));
        Ok(())
    }

    #[test]
    fn framing_rays_start_in_front_of_every_shown_part() -> TestResult {
        // 只看 1.6 mm 高的一块时眼点离目标 2 mm；射线仍要从盖板之上发出。
        let mut chosen = request(None, None);
        chosen.context = vec!["1/4".to_owned()];
        chosen.direction = Some(sop_model::ViewDirection::Top);
        chosen.framing = Some(sop_model::Framing {
            target: [0.0, 0.0, 5.0],
            distance: 2.0,
        });
        let (view, _, rays) = render_with(cover_above, &chosen)?;
        assert!(!rays.is_empty());
        assert!(rays.iter().all(|ray| vec3_of(&ray["origin"])[2] > 102.0));
        assert!(
            view.view.anchors.is_empty(),
            "盖板挡住的焦点件不能记为看得见"
        );
        assert_eq!(
            view.occlusions,
            vec![crate::FocusOcclusion {
                focus: "1/2".to_owned(),
                blockers: vec!["1/4".to_owned()],
            }]
        );
        assert!(view.findings.iter().any(|f| f.message.contains("未命中")));
        assert!(
            view.findings
                .iter()
                .any(|f| f.message.contains("挡在前面的是 1/4"))
        );
        Ok(())
    }

    #[test]
    fn framed_overview_reaches_as_far_as_the_fitted_overview() -> TestResult {
        let mut chosen = request(None, None);
        chosen.purpose = ViewPurpose::Overview;
        chosen.view_direction = Some(LOOK);
        chosen.framing = Some(sop_model::Framing {
            target: [0.0, 0.0, 5.0],
            distance: 2.0,
        });
        let (view, calls, rays) = render_with(focus_first, &chosen)?;
        assert_eq!(recipe_camera(&view)?.target, [0.0, 0.0, 5.0]);
        assert!(calls.iter().any(|call| call == "render.camera.fit"));
        let center = [0.0, 0.0, 5.0];
        assert!(!rays.is_empty());
        assert!(rays.iter().all(|ray| {
            let origin = vec3_of(&ray["origin"]);
            dot(sub(center, origin), vec3_of(&ray["dir"])) >= 10.0 * FIT_DISTANCE
        }));
        Ok(())
    }

    #[test]
    fn overview_turns_to_the_direction_and_keeps_fit_framing() -> TestResult {
        let mut chosen = request(None, None);
        chosen.purpose = ViewPurpose::Overview;
        chosen.view_direction = Some(LOOK);
        let (view, _, _) = render_with(focus_first, &chosen)?;
        let camera = recipe_camera(&view)?;
        assert!(norm(sub(camera.target, FIT_TARGET)) < 1e-9);
        assert!((norm(sub(camera.target, camera.eye)) - FIT_DISTANCE).abs() < 1e-9);
        assert!(norm(sub(unit(sub(camera.target, camera.eye)), unit(LOOK))) < 1e-9);
        Ok(())
    }

    #[test]
    fn recipe_camera_renders_the_same_camera_again() -> TestResult {
        let mut first = request(None, None);
        first.view_direction = Some(LOOK);
        let camera = recipe_camera(&render_with(focus_first, &first)?.0)?;

        let mut again = request(None, None);
        again.view_direction = Some(sub(camera.target, camera.eye));
        let repeat = recipe_camera(&render_with(focus_first, &again)?.0)?;
        assert!(norm(sub(camera.eye, repeat.eye)) < 1e-9);
        assert!(norm(sub(camera.target, repeat.target)) < 1e-9);
        assert!((camera.scale - repeat.scale).abs() < 1e-9);
        assert_eq!(
            (camera.up, camera.projection),
            (repeat.up, repeat.projection)
        );
        Ok(())
    }

    #[test]
    fn steep_view_from_the_open_side_is_tried_on_either_side() -> TestResult {
        for (side, same_side) in [
            (Side::Front, false),
            (Side::Back, false),
            (Side::Back, true),
        ] {
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut renderer = Fake::new(&world, png(true)?, deep_cavity).renderer(dir.path());
            let mut order = request(None, None);
            order.side = side;
            let view = if same_side {
                renderer.render_on_requested_side(&order)?
            } else {
                renderer.render(&order)?
            };
            assert_eq!(view.metrics.visible_focus, 1, "{side:?}");
            let camera = recipe_camera(&view)?;
            let look = unit(sub(camera.target, camera.eye));
            assert!(
                (look[2] - STEEP_PITCH.sin()).abs() < 1e-9,
                "{side:?}：{look:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn view_direction_rejects_back_side_preset_and_zero() -> TestResult {
        let mut back = request(None, None);
        back.side = Side::Back;
        let mut preset = request(None, None);
        preset.direction = Some(sop_model::ViewDirection::Front);
        let mut zero = request(None, None);
        zero.view_direction = Some([0.0; 3]);
        for (mut bad, expected) in [
            (back, "side 只能为 front"),
            (zero, "观察方向无效"),
            (preset, "只能选一个"),
        ] {
            bad.view_direction.get_or_insert(LOOK);
            let message = bad.check().err().map(|e| e.to_string()).unwrap_or_default();
            assert!(message.contains(expected), "{message}");
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut renderer = Fake::new(&world, png(true)?, focus_first).renderer(dir.path());
            assert!(matches!(
                renderer.render(&bad),
                Err(RenderError::Invalid(_))
            ));
            assert!(see(&world).calls.is_empty(), "不碰会话就拒绝");
        }
        Ok(())
    }

    #[test]
    fn explode_unlocks_moves_and_restores() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut renderer = Fake::new(&world, png(true)?, focus_first).renderer(dir.path());
        let view = renderer.render(&request(Some(AUTO), None))?;

        let world = see(&world);
        assert!(world.restored(), "移动和解锁都应撤回");
        assert!(!renderer.is_broken());
        let order: Vec<Option<usize>> = [
            "edit.checkpoint",
            "component.unlock",
            "occurrence.move",
            "screenshot",
            "edit.restore_checkpoint",
        ]
        .iter()
        .map(|call| world.index(call))
        .collect();
        assert!(order.iter().all(Option::is_some), "{:?}", world.calls);
        assert!(
            order.windows(2).all(|pair| pair[0] < pair[1]),
            "{:?}",
            world.calls
        );
        // 还原后重新核对了焦点件位置和刚性组。
        let restored_at = world.index("edit.restore_checkpoint").unwrap_or_default();
        let after = &world.calls[restored_at..];
        assert!(after.iter().any(|c| c == "occurrence.properties"));
        assert!(after.iter().any(|c| c == "joint.list"));
        // 不给方向：参照件中心 (0,0,-10) 指向焦点件中心 (0,0,5)；不给距离：焦点件对角线长。
        let expected = 300.0_f64.sqrt();
        assert_eq!(world.moves.len(), 1);
        let moved = world.moves[0];
        assert!(
            moved[0].abs() < 1e-9 && moved[1].abs() < 1e-9 && (moved[2] - expected).abs() < 1e-9
        );
        // 每个焦点件的第一条射线是中心射线，应穿过移开后的焦点件中心 (0,0,5+√300)。
        let ray = world.rays.first().ok_or("应发出拾取射线")?;
        let (origin, dir) = (vec3_of(&ray["origin"]), vec3_of(&ray["dir"]));
        let center = [0.0, 0.0, 5.0 + expected];
        let along = dot(sub(center, origin), dir);
        let miss = norm(sub(sub(center, origin), scale(dir, along)));
        assert!(miss < 1e-6, "中心射线离移开后的中心 {miss} mm");

        let ViewSource::Cad { recipe } = &view.view.source else {
            return Err("应带 CAD 配方".into());
        };
        let explode = recipe.explode.ok_or("配方应记下爆炸位移")?;
        let direction = explode.direction.ok_or("配方应记下解析后的方向")?;
        assert!(norm(sub(direction, [0.0, 0.0, 1.0])) < 1e-12);
        assert!(
            explode
                .distance
                .is_some_and(|d| (d - expected).abs() < 1e-9)
        );
        assert!(recipe.section.is_none());
        assert!(recipe.verified.iter().all(|source| {
            source
                .note
                .as_deref()
                .is_some_and(|note| note.contains("爆炸位移后"))
        }));
        assert_eq!(view.view.anchors.len(), 1);
        assert!(view.findings.iter().all(|f| !f.id.ends_with(":blank")));
        Ok(())
    }

    fn vec3_of(value: &Value) -> Vec3 {
        std::array::from_fn(|i| value[i].as_f64().unwrap_or_default())
    }

    fn focus_target(path: &[u64]) -> crate::FocusTarget {
        crate::FocusTarget {
            occurrence: join(path),
            label: None,
        }
    }

    #[test]
    fn explode_moves_only_the_topmost_focus_once() -> TestResult {
        // 上下级都是合法焦点，顺序不能决定移动哪个实例。
        let cases: [&[&[u64]]; 2] = [&[&FOCUS, &CHILD], &[&CHILD, &FOCUS]];
        for focus in cases {
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut renderer = Fake::new(&world, png(true)?, child_first).renderer(dir.path());
            let mut request = request(Some(AUTO), None);
            // 面板只放得下一个标注框，件名不同才不会合成一个标注。
            request.focus = focus
                .iter()
                .map(|path| crate::FocusTarget {
                    label: Some(join(path)),
                    ..focus_target(path)
                })
                .collect();
            let view = renderer.render(&request)?;

            let world = see(&world);
            assert_eq!(world.moves.len(), 1, "{focus:?}：只移最上级一次");
            assert!(world.restored(), "{focus:?}：移动和解锁都应撤回");
            assert!(!renderer.is_broken(), "{focus:?}");
            assert_eq!(view.view.anchors.len(), 2, "{focus:?}：两个标注都有锚点");
            let ids: Vec<_> = view
                .callouts
                .iter()
                .map(|callout| callout.id.clone())
                .collect();
            assert_eq!(
                ids,
                focus
                    .iter()
                    .map(|path| callout_id(&request.callout_prefix, path))
                    .collect::<Vec<_>>()
            );
        }
        Ok(())
    }

    #[test]
    fn explode_rejects_repeated_occurrence_before_calling_engine() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut renderer = Fake::new(&world, png(true)?, child_first).renderer(dir.path());
        for duplicate in ["1/2", " 01 / 002 "] {
            let mut order = request(Some(AUTO), None);
            order.focus.push(crate::FocusTarget {
                occurrence: duplicate.into(),
                label: None,
            });
            assert!(
                matches!(order.check(), Err(RenderError::Invalid(reason)) if reason.contains("只需标注一次")),
                "{duplicate}",
            );
            assert!(
                matches!(renderer.render(&order), Err(RenderError::Invalid(reason)) if reason.contains("只需标注一次")),
                "{duplicate}",
            );
        }
        let world = see(&world);
        assert!(world.calls.is_empty(), "{:?}", world.calls);
        assert!(world.restored());
        assert!(!renderer.is_broken());
        Ok(())
    }

    #[test]
    fn movable_skips_duplicates_and_parts_under_another_focus() {
        let part = |path: &[u64]| Part {
            path: path.to_vec(),
            name: "件:1".to_owned(),
            bounds: Bounds {
                min: [0.0; 3],
                max: [1.0; 3],
            },
            definitions: Vec::new(),
        };
        let focus = [
            part(&[2, 16, 22]),
            part(&[2, 1]),
            part(&[2, 16]),
            part(&[2, 16]),
            part(&[2, 1, 7]),
        ];
        let paths: Vec<&[u64]> = movable(&focus)
            .into_iter()
            .map(|part| part.path.as_slice())
            .collect();
        assert_eq!(paths, [&[2, 1][..], &[2, 16][..]]);
    }

    #[test]
    fn refused_moves_fail_and_restore() -> TestResult {
        let cases = [
            (
                Quirks {
                    revert_moves: true,
                    ..Quirks::default()
                },
                "被关节固定",
            ),
            (
                Quirks {
                    stuck: true,
                    ..Quirks::default()
                },
                "不在预期位置",
            ),
        ];
        for (quirks, expected) in cases {
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut fake = Fake::new(&world, png(true)?, focus_first);
            fake.quirks = quirks;
            let mut renderer = fake.renderer(dir.path());
            let result = renderer.render(&request(Some(AUTO), None));
            assert!(
                matches!(&result, Err(RenderError::Command { message, .. }) if message.contains(expected)),
                "{expected}：{:?}",
                result.err()
            );
            let world = see(&world);
            assert!(world.index("screenshot").is_none(), "{expected}：不应出图");
            assert!(world.restored(), "{expected}：解锁应撤回");
            assert!(!renderer.is_broken(), "{expected}：复原核对通过");
        }
        Ok(())
    }

    #[test]
    fn explode_failures_still_restore() -> TestResult {
        for fail in [
            "component.unlock",
            "occurrence.move",
            "view.pick",
            "screenshot",
        ] {
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut fake = Fake::new(&world, png(true)?, focus_first);
            fake.fail = Some(fail);
            let mut renderer = fake.renderer(dir.path());
            let result = renderer.render(&request(Some(AUTO), None));
            assert!(
                matches!(result, Err(RenderError::Command { .. })),
                "{fail}：应返回原来的错误"
            );
            let world = see(&world);
            assert!(
                world.index("edit.restore_checkpoint").is_some(),
                "{fail}：应还原检查点"
            );
            assert!(world.restored(), "{fail}：移动和解锁都应撤回");
            assert!(!renderer.is_broken(), "{fail}：复原核对通过，会话可继续用");
        }
        Ok(())
    }

    #[test]
    fn incomplete_restore_breaks_the_session() -> TestResult {
        let quirk = |set: fn(&mut Quirks)| {
            let mut quirks = Quirks::default();
            set(&mut quirks);
            quirks
        };
        let cases = [
            ("还原后没撤回移动", quirk(|q| q.keep_moves = true), None),
            (
                "还原后刚性组没恢复",
                quirk(|q| q.keep_unlocked = true),
                None,
            ),
            (
                "restored 为 false",
                quirk(|q| q.refuse_restore = true),
                None,
            ),
            (
                "restore_checkpoint 报错",
                Quirks::default(),
                Some("edit.restore_checkpoint"),
            ),
        ];
        for (case, quirks, fail) in cases {
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut fake = Fake::new(&world, png(true)?, focus_first);
            fake.quirks = quirks;
            fake.fail = fail;
            let mut renderer = fake.renderer(dir.path());
            let result = renderer.render(&request(Some(AUTO), None));
            assert!(
                matches!(result, Err(RenderError::Restore(_))),
                "{case}：{:?}",
                result.err()
            );
            assert!(renderer.is_broken(), "{case}：会话应标为中断");
            assert!(matches!(
                renderer.render(&request(None, None)),
                Err(RenderError::Broken)
            ));
        }
        Ok(())
    }

    #[test]
    fn section_skips_cut_away_hits_and_clears() -> TestResult {
        let plane = SectionPlane {
            origin: [0.0, 0.0, 5.0],
            normal: [0.0, 0.0, 2.0],
        };
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut renderer = Fake::new(&world, png(true)?, context_in_front).renderer(dir.path());
        let view = renderer.render(&request(None, Some(plane)))?;
        {
            let world = see(&world);
            assert!(!world.sectioned, "出图后应清除剖切");
            assert_eq!(
                world
                    .calls
                    .iter()
                    .filter(|c| *c == "inspect.section")
                    .count(),
                2
            );
            // 保留剖切面之前的射线起点。
            assert!(
                world
                    .rays
                    .iter()
                    .all(|ray| vec3_of(&ray["origin"])[2] > 5.0)
            );
        }
        let anchor = view.view.anchors.first().ok_or("焦点件应有锚点")?;
        assert_eq!(anchor.point, [0.0, 0.0, 2.0]);
        assert_eq!(anchor.occurrence_path.as_deref(), Some("1/2"));
        assert!(!renderer.is_broken());
        let ViewSource::Cad { recipe } = &view.view.source else {
            return Err("应带 CAD 配方".into());
        };
        // 配方记下单位法向的剖切平面。
        assert_eq!(
            recipe.section,
            Some(SectionPlane {
                origin: [0.0, 0.0, 5.0],
                normal: [0.0, 0.0, 1.0],
            })
        );
        assert!(recipe.explode.is_none());

        // 不剖切时参照件挡在前面，焦点件没有锚点。
        let plain = renderer.render(&request(None, None))?;
        assert!(plain.view.anchors.is_empty());

        // 剖掉下方时相机翻到下方往上看。
        let below = SectionPlane {
            normal: [0.0, 0.0, -1.0],
            ..plane
        };
        let view = renderer.render(&request(None, Some(below)))?;
        let ViewSource::Cad { recipe } = &view.view.source else {
            return Err("应带 CAD 配方".into());
        };
        assert!(recipe.camera.eye[2] < recipe.camera.target[2]);
        assert!(
            see(&world)
                .rays
                .iter()
                .all(|ray| vec3_of(&ray["origin"])[2] < 5.0)
        );
        Ok(())
    }

    const SIDEWAYS: SectionPlane = SectionPlane {
        origin: [0.0; 3],
        normal: [1.0, 0.0, 0.0],
    };

    #[test]
    fn failed_section_clear_breaks_the_session() -> TestResult {
        // 设剖切和清除都失败。
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut fake = Fake::new(&world, png(true)?, focus_first);
        fake.fail = Some("inspect.section");
        let mut renderer = fake.renderer(dir.path());
        assert!(renderer.render(&request(None, Some(SIDEWAYS))).is_err());
        assert!(renderer.is_broken());

        // 只有清除失败：出图本身成功，也要报恢复失败并中断会话。
        let world = World::locked();
        let mut fake = Fake::new(&world, png(true)?, focus_first);
        fake.quirks.fail_clear = true;
        let mut renderer = fake.renderer(dir.path());
        let result = renderer.render(&request(None, Some(SIDEWAYS)));
        assert!(matches!(result, Err(RenderError::Restore(_))));
        assert!(see(&world).index("screenshot").is_some());
        assert!(renderer.is_broken());
        Ok(())
    }

    #[test]
    fn section_is_cleared_when_a_later_step_fails() -> TestResult {
        for fail in ["view.pick", "screenshot"] {
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut fake = Fake::new(&world, png(true)?, focus_first);
            fake.fail = Some(fail);
            let mut renderer = fake.renderer(dir.path());
            let result = renderer.render(&request(None, Some(SIDEWAYS)));
            assert!(matches!(result, Err(RenderError::Command { .. })), "{fail}");
            let world = see(&world);
            assert_eq!(
                world
                    .calls
                    .iter()
                    .filter(|c| *c == "inspect.section")
                    .count(),
                2,
                "{fail}：设过剖切就要清除"
            );
            assert!(!world.sectioned, "{fail}：剖切应已清除");
            assert!(!renderer.is_broken(), "{fail}");
        }
        Ok(())
    }

    #[test]
    fn explode_and_section_requests_are_checked() {
        let mut no_context = request(Some(AUTO), None);
        no_context.context.clear();
        assert!(no_context.check().is_err());
        let zero = Explode {
            direction: Some([0.0; 3]),
            distance: None,
        };
        assert!(request(Some(zero), None).check().is_err());
        let negative = Explode {
            direction: None,
            distance: Some(-1.0),
        };
        assert!(request(Some(negative), None).check().is_err());
        let flat = SectionPlane {
            origin: [0.0; 3],
            normal: [0.0; 3],
        };
        assert!(request(None, Some(flat)).check().is_err());
        // 剖视图只出正面：背面和双面会被剖切面的朝向悄悄改掉。
        assert!(request(None, Some(SIDEWAYS)).check().is_ok());
        for side in [Side::Back, Side::Both] {
            let mut flipped = request(None, Some(SIDEWAYS));
            flipped.side = side;
            assert!(flipped.check().is_err(), "{side:?}");
        }
        let given = Explode {
            direction: Some([0.0, 2.0, 0.0]),
            distance: Some(30.0),
        };
        let part = |path: [u64; 2]| Part {
            path: path.to_vec(),
            name: "件:1".to_owned(),
            bounds: Bounds {
                min: [0.0; 3],
                max: [1.0; 3],
            },
            definitions: Vec::new(),
        };
        let resolved = resolve_explode(&given, &[part(FOCUS)], &[part(CONTEXT)]).ok();
        assert_eq!(
            resolved,
            Some(Explode {
                direction: Some([0.0, 1.0, 0.0]),
                distance: Some(30.0),
            })
        );
        assert_eq!(resolved.map(offset_of), Some([0.0, 30.0, 0.0]));
        // 焦点件和参照件中心重合时无法定方向。
        assert!(resolve_explode(&AUTO, &[part(FOCUS)], &[part(CONTEXT)]).is_err());
    }

    #[test]
    fn self_check_flags_blank_frames_and_tiny_focus() -> TestResult {
        assert!(content_share(&png(false)?)? < MIN_CONTENT_SHARE);
        assert!(content_share(&png(true)?)? > 0.1);

        let part = Part {
            path: FOCUS.to_vec(),
            name: "件:1".to_owned(),
            bounds: Bounds {
                min: [0.0; 3],
                max: [1.0; 3],
            },
            definitions: Vec::new(),
        };
        let shot = |png: Vec<u8>, distance: f64| Shot {
            orbit: Orbit {
                target: [0.5; 3],
                yaw: DEFAULT_YAW,
                pitch: DEFAULT_PITCH,
                distance,
            },
            png,
            focus: vec![part.clone()],
            sights: vec![Sight {
                hit: None,
                seen: RAYS_PER_FOCUS,
                ..Sight::default()
            }],
            explode: None,
            section: None,
            shared_appearance: false,
            shared_focus_definitions: false,
            alternate_side: false,
            size: [128, 96],
        };
        let request = request(None, None);
        let ids = |shot: &Shot| -> Vec<String> {
            self_check(&request, shot, [128, 96])
                .into_iter()
                .map(|finding| finding.id)
                .collect()
        };
        assert!(ids(&shot(png(true)?, 2.0)).is_empty());
        assert_eq!(ids(&shot(png(false)?, 2.0)), ["render:Panel_T_0:blank"]);
        assert_eq!(
            ids(&shot(png(true)?, 1000.0)),
            ["render:Panel_T_0:focus-share"]
        );
        let mut broken = b"\x89PNG\r\n\x1a\n".to_vec();
        broken.extend_from_slice(b"not a png");
        assert_eq!(ids(&shot(broken, 2.0)), ["render:Panel_T_0:blank"]);
        Ok(())
    }

    #[test]
    fn only_colliding_default_callouts_are_qualified_by_the_full_path() {
        let fixture = |path, name: &str| Part {
            path,
            name: name.into(),
            definitions: Vec::new(),
            bounds: Bounds {
                min: [0.; 3],
                max: [1.; 3],
            },
        };
        let parts = [
            fixture(vec![2, 4, 6], "支架:1"),
            fixture(vec![2, 7, 6], "支架:1"),
            fixture(vec![2, 7, 9], "垫圈:1"),
        ];
        let mut targets: Vec<_> = parts.iter().map(|part| focus_target(&part.path)).collect();
        assert_eq!(
            callout_labels(&parts, &targets, None),
            ["[2/4/6] 支架", "[2/7/6] 支架", "垫圈"]
        );
        targets[0].label = Some("支架".into());
        assert_eq!(
            callout_labels(&parts, &targets, None),
            ["支架", "[2/7/6] 支架", "垫圈"]
        );
    }

    #[test]
    fn accent_model_colors_a_single_focus_restores_and_persists_style() -> TestResult {
        for purpose in [ViewPurpose::LocalAssembly, ViewPurpose::Foolproof] {
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut renderer = Fake::new(&world, png(true)?, focus_first).renderer(dir.path());
            let mut order = request(None, None);
            order.style = Some(RenderStyle::AccentModel);
            order.purpose = purpose;
            order.context.clear();
            let view = renderer.render(&order)?;
            {
                let state = see(&world);
                assert_eq!(state.colors.len(), 1, "{purpose:?}：{:?}", state.colors);
                assert_eq!(state.colors[0]["components"], json!(["2"]));
                assert_eq!(state.colors[0]["color"], FOCUS_PALETTE[0]);
                assert_ne!(state.colors[0]["color"], WHITE_MODEL);
                assert_eq!(
                    state.cleared_colors.len(),
                    1,
                    "{purpose:?}：出图后应清除着色"
                );
                assert_eq!(state.cleared_colors[0]["components"], json!(["2"]));
                assert!(state.restored());
            }
            assert!(!renderer.is_broken());
            let ViewSource::Cad { recipe } = &view.view.source else {
                return Err("应带 CAD 配方".into());
            };
            assert_eq!(recipe.style, Some(RenderStyle::AccentModel));
            let value = serde_json::to_value(recipe.as_ref())?;
            assert_eq!(value["style"], "accentModel");
            let round_trip: CadRecipe = serde_json::from_value(value)?;
            assert_eq!(round_trip.style, Some(RenderStyle::AccentModel));
        }
        assert_eq!(
            serde_json::to_value(RenderStyle::AccentModel)?,
            json!("accentModel")
        );
        assert_eq!(
            serde_json::from_value::<RenderStyle>(json!("accentModel"))?,
            RenderStyle::AccentModel
        );
        Ok(())
    }

    #[test]
    fn accent_model_keeps_references_white_and_rejects_overview() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut renderer = Fake::new(&world, png(true)?, focus_first).renderer(dir.path());
        let mut order = request(None, None);
        order.style = Some(RenderStyle::AccentModel);
        let _ = renderer.render(&order)?;
        {
            let state = see(&world);
            let reference = state
                .colors
                .iter()
                .find(|value| value["components"] == json!(["3"]))
                .ok_or("参照件应着白模色")?;
            assert_eq!(reference["color"], WHITE_MODEL);
            let focus = state
                .colors
                .iter()
                .find(|value| value["components"] == json!(["2"]))
                .ok_or("焦点件应着强调色")?;
            assert_ne!(focus["color"], WHITE_MODEL);
            assert!(state.cleared_colors.iter().any(|value| {
                value["components"]
                    .as_array()
                    .is_some_and(|items| items.len() == 2)
            }));
        }
        let mut overview = request(None, None);
        overview.style = Some(RenderStyle::AccentModel);
        overview.purpose = ViewPurpose::Overview;
        overview.focus.clear();
        overview.context.clear();
        assert!(matches!(
            overview.check(),
            Err(RenderError::Invalid(message)) if message.contains("仅适用于局部图")
        ));
        Ok(())
    }

    #[test]
    fn accent_model_groups_explicit_selection_items_instead_of_display_names() -> TestResult {
        let make = || {
            let mut order = request(None, None);
            order.context.clear();
            order.focus = ["1/2", "1/3"]
                .into_iter()
                .map(|occurrence| crate::FocusTarget {
                    occurrence: occurrence.into(),
                    label: None,
                })
                .collect();
            order
        };
        let dir = tempfile::tempdir()?;

        let world = World::locked();
        let mut classic = Fake::new(&world, png(true)?, focus_first).renderer(dir.path());
        let _ = classic.render(&make())?;
        {
            let state = see(&world);
            assert_eq!(state.colors.len(), 1, "既有同名分组和白模细节保持不变");
            assert_eq!(state.colors[0]["color"], WHITE_MODEL);
            assert_eq!(state.colors[0]["components"], json!(["2", "3"]));
        }

        let mut accent = make();
        accent.style = Some(RenderStyle::AccentModel);
        let world = World::locked();
        let mut renderer = Fake::new(&world, png(true)?, focus_first).renderer(dir.path());
        let _ = renderer.render(&accent)?;
        let state = see(&world);
        assert_eq!(state.colors.len(), 2, "{:?}", state.colors);
        assert_eq!(state.colors[0]["components"], json!(["2"]));
        assert_eq!(state.colors[1]["components"], json!(["3"]));
        assert_ne!(state.colors[0]["color"], state.colors[1]["color"]);
        assert_eq!(state.colors[0]["color"], FOCUS_PALETTE[0]);
        assert_eq!(state.colors[1]["color"], "#2563EB");
        Ok(())
    }

    #[test]
    fn accent_model_warns_when_focus_and_reference_share_a_definition() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut fake = Fake::new(&world, png(true)?, focus_first);
        fake.shared_component = Some(9);
        let mut renderer = fake.renderer(dir.path());
        let mut order = request(None, None);
        order.style = Some(RenderStyle::AccentModel);
        let view = renderer.render(&order)?;
        {
            let state = see(&world);
            assert!(
                state
                    .colors
                    .iter()
                    .all(|value| value["color"] == WHITE_MODEL),
                "共享定义不能把参照误染成焦点色：{:?}",
                state.colors
            );
            assert!(
                state
                    .colors
                    .iter()
                    .any(|value| value["components"] == json!(["9"]))
            );
            assert!(
                state
                    .cleared_colors
                    .iter()
                    .any(|value| value["components"] == json!(["9"]))
            );
        }
        let shared = view
            .findings
            .iter()
            .find(|finding| finding.id.ends_with(":shared-appearance"))
            .ok_or("应报告共享定义")?;
        assert!(shared.message.contains("白模"), "{}", shared.message);
        Ok(())
    }

    #[test]
    fn accent_model_keeps_selected_prefab_instances_colored_and_warns() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut fake = Fake::new(&world, png(true)?, focus_first);
        fake.shared_component = Some(9);
        let mut renderer = fake.renderer(dir.path());
        let mut order = request(None, None);
        order.style = Some(RenderStyle::AccentModel);
        order.context.clear();
        order.focus = ["1/2", "1/3"]
            .into_iter()
            .map(|occurrence| crate::FocusTarget {
                occurrence: occurrence.into(),
                label: None,
            })
            .collect();
        let view = renderer.render(&order)?;
        let state = see(&world);
        assert_eq!(state.colors.len(), 1, "{:?}", state.colors);
        assert_eq!(state.colors[0]["components"], json!(["9"]));
        assert_ne!(state.colors[0]["color"], WHITE_MODEL);
        assert!(
            view.findings
                .iter()
                .any(|finding| finding.id.ends_with(":shared-focus-definition"))
        );
        Ok(())
    }

    fn style_definition(id: u64, path: &[u64], size: [f64; 3]) -> PlacedDefinition {
        PlacedDefinition {
            id,
            path: path.to_vec(),
            bounds: Some(Bounds {
                min: [0.0; 3],
                max: size,
            }),
        }
    }

    fn style_part(path: &[u64], name: &str, definitions: Vec<PlacedDefinition>) -> Part {
        Part {
            path: path.to_vec(),
            name: name.to_owned(),
            bounds: Bounds {
                min: [0.0; 3],
                max: [10.0; 3],
            },
            definitions,
        }
    }

    fn color_map(plan: &AppearancePlan) -> BTreeMap<u64, String> {
        plan.groups
            .iter()
            .flat_map(|group| {
                group
                    .components
                    .iter()
                    .map(|id| (id.parse::<u64>().unwrap_or_default(), group.color.clone()))
            })
            .collect()
    }

    #[test]
    fn accent_plan_distinguishes_subassembly_entities_and_highlights_main() {
        let subassembly = style_part(
            &[2],
            "组件:1",
            vec![
                style_definition(12, &[2, 2], [2.0, 2.0, 2.0]),
                style_definition(11, &[2, 1], [10.0, 10.0, 4.0]),
                style_definition(13, &[2, 3], [3.0, 3.0, 3.0]),
            ],
        );
        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[subassembly],
            &[],
            &[],
            &[],
        );
        assert!(!plan.shared_appearance && !plan.shared_focus_definitions);
        assert!(plan.references.is_empty() && plan.neutral_focus.is_empty());
        let colors = color_map(&plan);
        assert_eq!(colors.len(), 3, "{colors:?}");
        assert_eq!(colors.get(&11).map(String::as_str), Some(FOCUS_PALETTE[0]));
        assert_ne!(colors.get(&12), colors.get(&13));
        for id in [11, 12, 13] {
            assert_ne!(colors.get(&id).map(String::as_str), Some(WHITE_MODEL));
        }

        // 直属实体优先于更大子件作为主要件。
        let direct = style_part(
            &[2],
            "组件:1",
            vec![
                style_definition(21, &[2, 1], [100.0, 100.0, 100.0]),
                style_definition(20, &[2], [2.0, 2.0, 2.0]),
            ],
        );
        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[direct],
            &[],
            &[],
            &[],
        );
        assert_eq!(
            color_map(&plan).get(&20).map(String::as_str),
            Some(FOCUS_PALETTE[0])
        );
    }

    #[test]
    fn accent_plan_colors_assembly_plus_part_and_two_assemblies() {
        let assembly = |path: Vec<u64>, main: u64, child: u64| {
            style_part(
                &path,
                "组件:1",
                vec![
                    style_definition(main, &path, [8.0, 8.0, 4.0]),
                    style_definition(child, &[path[0], 9], [3.0, 3.0, 3.0]),
                ],
            )
        };
        let part = style_part(&[4], "零件:1", vec![style_definition(30, &[4], [5.0; 3])]);
        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[assembly(vec![2], 10, 11), part],
            &[],
            &[],
            &[],
        );
        let colors = color_map(&plan);
        assert_eq!(colors.len(), 3, "{colors:?}");
        assert_eq!(colors.get(&10).map(String::as_str), Some(FOCUS_PALETTE[0]));
        assert_eq!(colors.get(&30).map(String::as_str), Some("#2563EB"));
        assert_ne!(colors.get(&11), colors.get(&10));
        assert_ne!(colors.get(&30), colors.get(&10));

        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[assembly(vec![2], 10, 11), assembly(vec![3], 20, 21)],
            &[],
            &[],
            &[],
        );
        let colors = color_map(&plan);
        assert_eq!(colors.get(&10).map(String::as_str), Some(FOCUS_PALETTE[0]));
        assert_eq!(colors.get(&20).map(String::as_str), Some("#2563EB"));
        assert_ne!(colors.get(&11), colors.get(&10));
        assert_ne!(colors.get(&21), colors.get(&20));
        assert!(!plan.shared_focus_definitions);
    }

    #[test]
    fn accent_plan_leaves_partially_shared_definitions_white_and_warns() {
        let first = style_part(
            &[2],
            "组件:1",
            vec![
                style_definition(10, &[2], [5.0; 3]),
                style_definition(12, &[2, 1], [1.0; 3]),
            ],
        );
        let second = style_part(
            &[3],
            "组件:2",
            vec![
                style_definition(20, &[3], [5.0; 3]),
                style_definition(12, &[3, 1], [1.0; 3]),
            ],
        );
        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[first, second],
            &[],
            &[],
            &[],
        );
        assert!(plan.shared_focus_definitions);
        assert_eq!(plan.neutral_focus, ["12"]);
        let colors = color_map(&plan);
        assert!(!colors.contains_key(&12), "{colors:?}");
        assert_eq!(colors.get(&10).map(String::as_str), Some(FOCUS_PALETTE[0]));
        assert_eq!(colors.get(&20).map(String::as_str), Some("#2563EB"));
    }

    fn style_target(occurrence: &str, label: Option<&str>) -> crate::FocusTarget {
        crate::FocusTarget {
            occurrence: occurrence.to_owned(),
            label: label.map(str::to_owned),
        }
    }

    #[test]
    fn accent_plan_groups_explicit_label_prefixes_across_different_definitions() {
        let first = style_part(
            &[2],
            "组件:1",
            vec![
                style_definition(10, &[2], [5.0; 3]),
                style_definition(11, &[2, 1], [1.0; 3]),
            ],
        );
        let second = style_part(&[3], "组件:2", vec![style_definition(20, &[3], [5.0; 3])]);
        let third = style_part(&[4], "零件:1", vec![style_definition(30, &[4], [5.0; 3])]);
        let fourth = style_part(&[5], "零件:2", vec![style_definition(40, &[5], [5.0; 3])]);
        let targets = [
            style_target("2", Some("1:引伸柱甲")),
            style_target("3", Some("1:引伸柱乙")),
            style_target("4", Some("2:抽头片")),
            style_target("5", Some("3:预制件")),
        ];
        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[first, second, third, fourth],
            &targets,
            &[],
            &[],
        );
        assert!(!plan.shared_appearance && !plan.shared_focus_definitions);
        let colors = color_map(&plan);
        assert_eq!(colors.len(), 5, "{colors:?}");
        for id in [10, 11, 20] {
            assert_eq!(colors.get(&id).map(String::as_str), Some("#EAB308"));
        }
        assert_eq!(colors.get(&30).map(String::as_str), Some("#DC2626"));
        assert_eq!(colors.get(&40).map(String::as_str), Some("#16A34A"));
    }

    #[test]
    fn accent_plan_keeps_prefix_color_for_selected_subsets_in_main_and_detail_views() {
        for purpose in [ViewPurpose::LocalAssembly, ViewPurpose::Foolproof] {
            let part = style_part(&[3], "组件:1", vec![style_definition(20, &[3], [5.0; 3])]);
            let targets = [style_target("3", Some("2:抽头片"))];
            let plan = plan_appearance(
                Some(RenderStyle::AccentModel),
                purpose,
                &[part],
                &targets,
                &[],
                &[],
            );
            let colors = color_map(&plan);
            assert_eq!(colors.get(&20).map(String::as_str), Some("#DC2626"));
            assert_ne!(colors.get(&20).map(String::as_str), Some(FOCUS_PALETTE[0]));
        }
    }

    #[test]
    fn accent_plan_keeps_ordinary_and_missing_labels_on_the_existing_palette() {
        let parts = || {
            [
                style_part(&[2], "组件:1", vec![style_definition(10, &[2], [5.0; 3])]),
                style_part(&[3], "组件:2", vec![style_definition(20, &[3], [5.0; 3])]),
            ]
        };
        for targets in [
            [style_target("2", Some("支架:1")), style_target("3", None)],
            [
                style_target("2", Some("9:其他")),
                style_target("3", Some("01:引伸柱")),
            ],
            [
                style_target("2", Some("说明 1:引伸柱")),
                style_target("3", Some("1：全角")),
            ],
        ] {
            let parts = parts();
            let plan = plan_appearance(
                Some(RenderStyle::AccentModel),
                ViewPurpose::LocalAssembly,
                &parts,
                &targets,
                &[],
                &[],
            );
            let colors = color_map(&plan);
            assert_eq!(colors.get(&10).map(String::as_str), Some(FOCUS_PALETTE[0]));
            assert_eq!(colors.get(&20).map(String::as_str), Some("#2563EB"));
        }
    }

    #[test]
    fn accent_plan_degrades_shared_definitions_and_references_with_labeled_focus() {
        let focus = style_part(&[2], "组件:1", vec![style_definition(10, &[2], [5.0; 3])]);
        let reference = style_part(&[3], "参照", vec![style_definition(10, &[3], [5.0; 3])]);
        let targets = [style_target("2", Some("1:引伸柱"))];
        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[focus],
            &targets,
            &[reference],
            &[],
        );
        assert!(plan.shared_appearance);
        assert_eq!(plan.references, ["10"]);
        assert!(plan.neutral_focus.is_empty(), "参照组已将此定义留白");
        assert!(plan.groups.is_empty(), "{:?}", plan.groups);

        let yellow = style_part(&[2], "组件:1", vec![style_definition(10, &[2], [5.0; 3])]);
        let red = style_part(&[3], "组件:2", vec![style_definition(10, &[3], [5.0; 3])]);
        let targets = [
            style_target("2", Some("1:引伸柱")),
            style_target("3", Some("2:抽头片")),
        ];
        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[yellow, red],
            &targets,
            &[],
            &[],
        );
        assert!(plan.shared_focus_definitions);
        assert_eq!(plan.neutral_focus, ["10"]);
        assert!(plan.groups.is_empty(), "{:?}", plan.groups);

        let one = style_part(&[2], "组件:1", vec![style_definition(10, &[2], [5.0; 3])]);
        let two = style_part(&[3], "组件:1", vec![style_definition(10, &[3], [5.0; 3])]);
        let targets = [
            style_target("2", Some("1:引伸柱甲")),
            style_target("3", Some("1:引伸柱乙")),
        ];
        let plan = plan_appearance(
            Some(RenderStyle::AccentModel),
            ViewPurpose::LocalAssembly,
            &[one, two],
            &targets,
            &[],
            &[],
        );
        assert!(plan.shared_focus_definitions);
        assert!(plan.neutral_focus.is_empty());
        assert_eq!(
            color_map(&plan).get(&10).map(String::as_str),
            Some("#EAB308")
        );
    }

    #[test]
    fn accent_plan_colors_repeats_when_the_reference_assembly_adds_no_other_placement() {
        let screw = |id: u64| {
            style_part(
                &[2, id],
                "螺钉",
                vec![style_definition(10, &[2, id], [1.0; 3])],
            )
        };
        let targets = [
            style_target("2/4", Some("1:螺钉")),
            style_target("2/5", Some("1:螺钉")),
        ];
        let plan = |placed: &[u64]| {
            let mut definitions = vec![style_definition(20, &[2], [9.0; 3])];
            definitions.extend(
                placed
                    .iter()
                    .map(|id| style_definition(10, &[2, *id], [1.0; 3])),
            );
            plan_appearance(
                Some(RenderStyle::AccentModel),
                ViewPurpose::LocalAssembly,
                &[screw(4), screw(5)],
                &targets,
                &[style_part(&[2], "腔体组件", definitions)],
                &[],
            )
        };

        let all_focused = plan(&[4, 5]);
        assert_eq!(
            color_map(&all_focused),
            BTreeMap::from([(10, "#EAB308".to_owned())])
        );
        assert!(!all_focused.shared_appearance && !all_focused.shared_focus_definitions);

        let one_left_out = plan(&[4, 5, 6]);
        assert!(one_left_out.shared_appearance);
        assert_eq!(one_left_out.references, ["10", "20"]);
        assert!(one_left_out.groups.is_empty(), "{:?}", one_left_out.groups);
    }

    /// 焦点件 `1/2` 有一个三面实体，参照件 `1/3` 的实体不着色。
    fn faced(world: &std::sync::Arc<std::sync::Mutex<World>>) -> Result<Fake, png::EncodingError> {
        let mut fake = Fake::new(world, png(true)?, focus_first);
        fake.bodies = vec![(2, "Pin", 3), (3, "Plate", 6)];
        Ok(fake)
    }

    fn pin_faces() -> Vec<Value> {
        (0..3)
            .map(|index| json!({ "body": "Pin", "point": [index, 0, 0] }))
            .collect()
    }

    fn faces_of(assigned: &[Value]) -> Vec<&Value> {
        assigned
            .iter()
            .filter(|value| value.get("faces").is_some())
            .collect()
    }

    #[test]
    fn focus_faces_are_recolored_and_cleared() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut renderer = faced(&world)?.renderer(dir.path());
        let mut order = request(None, None);
        order.style = Some(RenderStyle::AccentModel);
        order.focus = vec![style_target("1/2", Some("2:销"))];
        renderer.render(&order)?;
        let state = see(&world);
        let [painted] = faces_of(&state.colors)[..] else {
            return Err(format!("只应给焦点实体的面着色：{:?}", state.colors).into());
        };
        assert_eq!(painted["faces"], json!(pin_faces()));
        assert_eq!(painted["color"], "#DC2626");
        assert_eq!(
            faces_of(&state.cleared_colors),
            [&json!({ "faces": pin_faces(), "color": null })]
        );
        assert_eq!(
            state.calls.iter().filter(|id| *id == "model.faces").count(),
            1
        );
        drop(state);
        assert!(!renderer.is_broken());
        Ok(())
    }

    #[test]
    fn faces_of_several_bodies_go_into_one_command() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut fake = faced(&world)?;
        fake.bodies = vec![(2, "Pin", 3), (2, "Cap", 2)];
        fake.renderer(dir.path()).render(&request(None, None))?;
        let state = see(&world);
        for commands in [&state.colors, &state.cleared_colors] {
            let [only] = faces_of(commands)[..] else {
                return Err(format!("应合并成一条命令：{commands:?}").into());
            };
            assert_eq!(only["faces"].as_array().map(Vec::len), Some(5));
        }
        Ok(())
    }

    #[test]
    fn recolored_faces_are_cleared_when_the_shot_fails() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut fake = faced(&world)?;
        fake.fail = Some("screenshot");
        let mut renderer = fake.renderer(dir.path());
        assert!(renderer.render(&request(None, None)).is_err());
        assert!(!renderer.is_broken());
        let state = see(&world);
        assert_eq!(faces_of(&state.colors).len(), 1);
        assert_eq!(
            faces_of(&state.cleared_colors),
            [&json!({ "faces": pin_faces(), "color": null })]
        );
        Ok(())
    }

    #[test]
    fn marked_rows_are_restored_when_a_shot_fails() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut fake = faced(&world)?;
        fake.fail = Some("screenshot");
        let mut renderer = fake.renderer(dir.path());
        let marked = renderer.mark_rows(
            &crate::MarkRequest {
                rows: vec![crate::MarkedRow {
                    number: 7,
                    occurrences: vec!["2".to_owned()],
                }],
                backdrop: vec!["3".to_owned()],
                max_details: 1,
                time_limited: true,
            },
            &|_, _| Ok(crate::Surroundings::default()),
        );
        assert!(marked.is_err());
        assert!(!renderer.is_broken());
        let state = see(&world);
        let count = |id: &str| state.calls.iter().filter(|call| *call == id).count();
        assert_eq!(count("component.set_color"), 4, "两件各设一次、清一次");
        assert_eq!(count("inspect.colored_components"), 2, "识别色要关掉");
        assert_eq!(count("browser.visibility"), 2, "隔离后要撤回");
        Ok(())
    }

    #[test]
    fn ambiguous_or_crowded_bodies_keep_the_component_color_only() -> TestResult {
        for bodies in [
            vec![(2, "Pin", 3), (3, "Pin", 6)],
            vec![(2, "Pin", MAX_RECOLORED_FACES + 1)],
            ["A", "B", "C", "D", "E", "F"]
                .map(|name| (2, name, MAX_RECOLORED_FACES))
                .to_vec(),
        ] {
            let dir = tempfile::tempdir()?;
            let world = World::locked();
            let mut fake = faced(&world)?;
            fake.bodies = bodies;
            fake.renderer(dir.path()).render(&request(None, None))?;
            let state = see(&world);
            assert!(
                state
                    .colors
                    .iter()
                    .any(|value| value["components"] == json!(["2"]))
            );
            assert!(faces_of(&state.colors).is_empty(), "{:?}", state.colors);
            assert_eq!(state.index("model.faces"), None);
        }
        Ok(())
    }

    #[test]
    fn accent_model_applies_label_prefix_colors_and_restores() -> TestResult {
        let dir = tempfile::tempdir()?;
        let world = World::locked();
        let mut renderer = Fake::new(&world, png(true)?, focus_first).renderer(dir.path());
        let mut order = request(None, None);
        order.style = Some(RenderStyle::AccentModel);
        order.context.clear();
        order.focus = vec![
            style_target("1/2", Some("1:引伸柱")),
            style_target("1/3", Some("2:抽头片")),
        ];
        let _ = renderer.render(&order)?;
        let state = see(&world);
        let color = |component: &str| {
            state
                .colors
                .iter()
                .find(|value| value["components"] == json!([component]))
                .and_then(|value| value["color"].as_str())
                .map(str::to_owned)
        };
        assert_eq!(color("2").as_deref(), Some("#EAB308"));
        assert_eq!(color("3").as_deref(), Some("#DC2626"));
        assert_eq!(
            state.cleared_colors,
            [json!({"components":["2","3"],"color":null})]
        );
        assert!(state.restored());
        drop(state);
        assert!(!renderer.is_broken());
        Ok(())
    }

    #[test]
    fn accent_model_zooms_to_focus_neighborhood_when_reference_dwarfs_focus() {
        let screw = Bounds {
            min: [240.0, 40.0, 0.0],
            max: [246.0, 46.0, 10.0],
        };
        let long_plate = Bounds {
            min: [0.0, 0.0, -5.0],
            max: [300.0, 80.0, 10.0],
        };
        let close = local_framing_bounds(
            ViewPurpose::LocalAssembly,
            Some(RenderStyle::AccentModel),
            false,
            screw,
            long_plate,
            None,
        );
        assert!(close.diag() < long_plate.diag() * 0.25, "{close:?}");
        assert_eq!(close, screw.neighborhood(long_plate, LOCAL_MARGIN));

        let moved = screw.shifted([0.0, 0.0, 15.0]);
        let exploded = local_framing_bounds(
            ViewPurpose::LocalAssembly,
            Some(RenderStyle::AccentModel),
            true,
            moved,
            long_plate.union(moved),
            Some(screw),
        );
        assert!(exploded.diag() < long_plate.diag() * 0.4, "{exploded:?}");
        assert_eq!(
            exploded,
            screw
                .union(moved)
                .neighborhood(long_plate.union(moved), LOCAL_MARGIN)
        );

        let bracket = Bounds {
            min: [0.0, 0.0, 0.0],
            max: [100.0, 80.0, 40.0],
        };
        let pair = Bounds {
            min: [0.0, 0.0, 0.0],
            max: [180.0, 100.0, 50.0],
        };
        let whole = local_framing_bounds(
            ViewPurpose::LocalAssembly,
            Some(RenderStyle::AccentModel),
            false,
            bracket,
            pair,
            None,
        );
        assert_eq!(whole, pair);
    }
}
