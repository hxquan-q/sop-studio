//! 临时试拍与独立图集共用正式出图的相机和拾取规则。只有图集保存到项目。

use std::collections::BTreeMap;

use super::*;
pub(crate) mod bom_views;
pub(super) mod tightening;
use sop_ingest::{MatchReport, only_unsettled_shown, unsettled_claim};
use sop_model::{
    CadCandidateBounds, CadImageSize as Size, CadRecipe, Explode, Framing, Rect, RenderStyle,
    SectionPlane, Side, ViewDirection, ViewPurpose, ViewSource,
};
use sop_render::{
    FocusTarget, RenderError, RenderMetrics, RenderedView, Renderer, ViewRequest,
    canonical_occurrence_path,
};

/// 不填 size 时的预览像素尺寸。
const DEFAULT_SIZE: [u32; 2] = [1024, 768];
pub(crate) const MAX_LOCAL_INSTANCES: usize = 128;
/// 多视角对照页每格的默认像素尺寸；总图约 1292x972，便于一次看全四个候选。
const SHEET_CELL_SIZE: [u32; 2] = [640, 480];
const SHEET_KEYS: [&str; 4] = ["A", "B", "C", "D"];
const MIN_SIDE: u32 = 320;
const MAX_SIDE: u32 = 1600;
/// cad-illustration 的局部试拍参考线，不是正式图的放行条件。
const SMALL_FOCUS_SHARE: f64 = 0.05;
/// 与 sop-render 的面板换算一致：96 dpi 下一像素 9525 EMU，按两倍分辨率出图。
const EMU_PER_PIXEL: f64 = 9525.0;
const PIXEL_DENSITY: f64 = 2.0;
const CANDIDATE_TITLE: &str = "候选，待复核";

/// 认出图里哪些实例是没对上的 BOM 行的候选。没有导入记录时都不是。
#[derive(Default)]
pub(crate) struct Claims(Option<(Vec<BomLineReview>, MatchReport)>);

impl Claims {
    pub(crate) fn from_rows(rows: &[BomLineReview], matches: MatchReport) -> Self {
        Self(Some((rows.to_vec(), matches)))
    }

    pub(crate) fn load(store: &Store, pid: &str) -> sop_store::Result<Self> {
        Ok(Self(match ingest(store, pid)? {
            Some(record) => Some((bom_rows(store, pid)?, record.matches)),
            None => None,
        }))
    }

    /// 把这个实例或它的上级列为候选的 BOM 行，以及行里写的那个实例。一行可能同时列出上下级。
    pub(super) fn rows_of<'a>(&'a self, path: &str) -> Vec<(&'a BomLineReview, &'a str)> {
        let rows = self.0.as_ref().map_or(&[][..], |(rows, _)| rows);
        rows.iter()
            .flat_map(|row| row.occurrences().map(move |own| (row, own)))
            .filter(|(_, own)| within(path, own))
            .collect()
    }

    /// 焦点是候选，或藏完只剩候选时，在图名里标明；参照件是候选只写进警告。
    fn mark(
        &self,
        request: &ViewRequest,
        title: &mut String,
        warnings: &mut Vec<String>,
    ) -> Result<(), RenderError> {
        let focus = request.focus.iter().map(|target| target.occurrence.clone());
        let focus = canonical_paths(focus.collect())?;
        let context = canonical_paths(request.context.clone())?;
        let hidden = canonical_paths(request.hidden.clone())?;
        self.mark_references(&context, &hidden, warnings);
        let shown: Vec<&str> = focus.iter().chain(&context).map(String::as_str).collect();
        let shown = (request.purpose != ViewPurpose::Overview).then_some(&shown[..]);
        let left = (!hidden.is_empty())
            .then_some(self.0.as_ref())
            .flatten()
            .and_then(|(rows, matches)| only_unsettled_shown(rows, matches, shown, &hidden));
        let rows: BTreeMap<u32, &BomLineReview> = focus
            .iter()
            .filter_map(|path| self.waiting(path, &hidden))
            .chain(left)
            .map(|row| (row.bom_row, row))
            .collect();
        flag_candidates(rows.into_values(), title, warnings);
        Ok(())
    }

    fn waiting(&self, path: &str, hidden: &[String]) -> Option<&BomLineReview> {
        let (rows, matches) = self.0.as_ref()?;
        unsettled_claim(rows, matches, path, hidden)
    }

    fn mark_references(&self, context: &[String], hidden: &[String], warnings: &mut Vec<String>) {
        for path in context {
            if let Some(row) = self.waiting(path, hidden) {
                warnings.push(format!("参照件 {path} 是第{}行待复核的候选", row.bom_row));
            }
        }
    }
}

/// 图名标明画的是待复核的候选，警告最前面写各行的差异。
fn flag_candidates<'a>(
    rows: impl Iterator<Item = &'a BomLineReview>,
    title: &mut String,
    warnings: &mut Vec<String>,
) {
    let flags: Vec<String> = rows
        .map(|row| {
            let differences = bom_views::difference_text(row);
            format!("{CANDIDATE_TITLE}：第{}行{differences}", row.bom_row)
        })
        .collect();
    if !flags.is_empty() {
        *title = format!("{CANDIDATE_TITLE} · {title}");
        warnings.splice(0..0, flags);
    }
}

/// 出图用的项目、STEP 摘要和候选判定。
#[derive(Clone, Copy)]
pub(crate) struct Origin<'a> {
    pub project: &'a str,
    pub sha256: &'a str,
    pub claims: &'a Claims,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PreviewArgs {
    purpose: ViewPurpose,
    focus: Vec<FocusTarget>,
    intent: String,
    #[serde(default)]
    context: Vec<String>,
    #[serde(default)]
    hidden: Vec<String>,
    style: Option<RenderStyle>,
    direction: Option<ViewDirection>,
    view_direction: Option<[f64; 3]>,
    #[serde(default)]
    directions: Vec<ViewDirection>,
    #[serde(default)]
    view_directions: Vec<[f64; 3]>,
    framing: Option<Framing>,
    side: Option<Side>,
    explode: Option<Explode>,
    section: Option<SectionPlane>,
    size: Option<Size>,
}

/// 在正式出图的 order 结构上去掉图位，只出单张。
pub(super) fn schema() -> Value {
    let mut schema = super::view_schema();
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove("slot");
        properties.remove("cell");
        properties.insert(
            "side".into(),
            json!({"type": "string", "enum": ["front", "back"], "description": "不填为 front"}),
        );
        properties.insert(
            "directions".into(),
            json!({
                "type": "array", "minItems": 2, "maxItems": 4,
                "items": {"type": "string", "enum": ["isometric", "front", "top", "right"]},
                "description": "可选：同一要求按几个固定机位各拍一张并拼成 A/B/C/D 对照页；不能与 direction 或 viewDirection 同用",
            }),
        );
        properties.insert(
            "viewDirections".into(),
            json!({
                "type": "array", "minItems": 2, "maxItems": 4,
                "items": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                "description": "可选：按几个自定义观察方向各拍一张并拼成对照页；不能与 direction 或 viewDirection 同用，也不能和 directions 合计超过 4 个",
            }),
        );
        properties.insert(
            "size".into(),
            object(
                json!({
                    "width": {"type": "integer", "minimum": MIN_SIDE, "maximum": MAX_SIDE},
                    "height": {"type": "integer", "minimum": MIN_SIDE, "maximum": MAX_SIDE},
                }),
                &["width", "height"],
            ),
        );
    }
    schema["required"] = json!(["purpose", "focus", "intent"]);
    schema
}

pub(super) fn gallery_schema() -> Value {
    let mut view = schema();
    if let Some(fields) = view["properties"].as_object_mut() {
        for key in ["purpose", "directions", "viewDirections", "style"] {
            fields.remove(key);
        }
        fields.insert("subject".into(), json!({
            "type":"string", "enum":["part","detail","assembly","assemblyPart","assemblyPair","prefab"],
            "description":"零件、局部细节、组合件、组合件与零件、组合件与组合件、预制件。detail 用 direction 或 viewDirection 加 framing 指定细部。对照时分组着色用两个 focus，白模参照放在 context。"
        }));
    }
    view["required"] = json!(["subject", "intent", "focus"]);
    object(
        json!({"views": {"type":"array", "minItems":1, "maxItems":6, "items":view}}),
        &["views"],
    )
}

pub(super) fn assembly_schema() -> Value {
    object(
        json!({
            "focus": {
                "type": "array", "minItems": 1,
                "items": object(json!({
                    "occurrence": text("STEP 实例路径"),
                    "label": text("标注文字；可在同类件名称前加色组前缀 1: 黄、2: 红、3: 绿、4: 蓝、5: 紫、6: 橙、7: 青、8: 粉，两图沿用同组颜色"),
                }), &["occurrence"]),
                "description": "所装或要核对的实例，保留顺序和标签",
            },
            "context": {
                "type": "array", "minItems": 1, "items": {"type": "string"},
                "description": "整机参照实例路径，定位图必填",
            },
            "detail": {
                "type": "array", "minItems": 1,
                "items": text("从 focus 选取的局部目标完整实例路径"),
                "description": "局部配合图或独立结构图的焦点，须选自 focus",
            },
            "detailContext": ids("可选：局部配合图的近邻参照实例路径；省略或空数组时纯隔离渲染 detail 复合结构本身"),
            "detailIsolated": {
                "type": "boolean",
                "default": false,
                "description": "可选：为 true 时强制纯隔离渲染 detail（须配合空 detailContext，即使 detail 仅含单个子装配节点也可单独渲染）",
            },
            "direction": {
                "type": "string", "enum": ["isometric", "front", "top", "right"],
                "description": "可选：定位图固定正交机位，默认 top；与 viewDirection 互斥",
            },
            "viewDirection": {
                "type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3,
                "description": "可选：定位图观察方向，世界坐标（Z 轴朝上）中从相机指向目标的非零向量；与 direction 互斥，给出时不自动套用默认机位",
            },
            "detailDirection": {
                "type": "string", "enum": ["isometric", "front", "top", "right"],
                "description": "可选：局部配合图固定正交机位，默认 isometric；与 detailViewDirection 互斥",
            },
            "detailViewDirection": {
                "type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3,
                "description": "可选：局部配合图观察方向，世界坐标（Z 轴朝上）中从相机指向目标的非零向量；与 detailDirection 互斥，给出时不自动套用默认机位",
            },
            "hidden": ids("可选：两张图共用的隐藏实例路径，不能隐藏焦点目标"),
            "size": object(
                json!({
                    "width": {"type": "integer", "minimum": MIN_SIDE, "maximum": MAX_SIDE},
                    "height": {"type": "integer", "minimum": MIN_SIDE, "maximum": MAX_SIDE},
                }),
                &["width", "height"],
            ),
            "intent": text("两张图要让操作员看清什么"),
        }),
        &["focus", "context", "detail", "intent"],
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Location,
    Detail,
    Fastening,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Self::Location => "location",
            Self::Detail => "detail",
            Self::Fastening => "fastening",
        }
    }
}

pub(crate) struct Subject {
    kind: ArtifactKind,
    request: ViewRequest,
    role: Option<Role>,
    /// 不按 `role` 起图名时用它。
    title: Option<String>,
}

pub(super) fn subjects(args: Value) -> Result<Vec<Subject>, RenderError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Gallery {
        views: Vec<serde_json::Map<String, Value>>,
    }
    let gallery: Gallery =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(e.to_string()))?;
    if !(1..=6).contains(&gallery.views.len()) {
        return Err(RenderError::Invalid("一次展示 1 至 6 张独立局部图".into()));
    }
    gallery
        .views
        .into_iter()
        .map(|mut args| {
            let kind: ArtifactKind =
                serde_json::from_value(args.remove("subject").unwrap_or_default())
                    .map_err(|_| RenderError::Invalid("每张图必须指定 subject".into()))?;
            if matches!(kind, ArtifactKind::Docx | ArtifactKind::Xlsx)
                || ["purpose", "style", "directions", "viewDirections"]
                    .iter()
                    .any(|key| args.contains_key(*key))
            {
                return Err(RenderError::Invalid(
                    "请用局部图 subject 和单个视角；多视角试拍用 cad_preview".into(),
                ));
            }
            args.insert("purpose".into(), json!("localAssembly"));
            args.insert("style".into(), json!("accentModel"));
            Subject::checked(kind, Value::Object(args))
        })
        .collect()
}

/// 解析成对装配图参数，返回整机定位与局部配合两个强调色局部图。两张图共用传入的隐藏清单。
pub(super) fn assembly_subjects(args: Value) -> Result<Vec<Subject>, RenderError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Assembly {
        focus: Vec<FocusTarget>,
        context: Vec<String>,
        detail: Vec<String>,
        #[serde(default)]
        detail_context: Vec<String>,
        #[serde(default)]
        detail_isolated: bool,
        direction: Option<ViewDirection>,
        view_direction: Option<[f64; 3]>,
        detail_direction: Option<ViewDirection>,
        detail_view_direction: Option<[f64; 3]>,
        #[serde(default)]
        hidden: Vec<String>,
        size: Option<Size>,
        intent: String,
    }
    let args: Assembly =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(e.to_string()))?;
    if args.focus.is_empty() {
        return Err(RenderError::Invalid("focus 至少需要一个目标实例".into()));
    }
    if args.context.is_empty() {
        return Err(RenderError::Invalid(
            "context 必填，请提供整机参照实例路径".into(),
        ));
    }
    if args.detail.is_empty() {
        return Err(RenderError::Invalid(
            "detail 至少列出一个从 focus 选取的局部目标".into(),
        ));
    }
    let mut focus: Vec<FocusTarget> = args
        .focus
        .into_iter()
        .map(|target| {
            Ok(FocusTarget {
                occurrence: canonical_occurrence_path(&target.occurrence)?,
                label: target.label,
            })
        })
        .collect::<Result<Vec<_>, RenderError>>()?;
    sop_render::group_assembly_targets(&mut focus);
    let context = canonical_paths(args.context)?;
    let detail = canonical_paths(args.detail)?;
    let detail_focus: Vec<FocusTarget> = detail
        .iter()
        .map(|path| {
            focus
                .iter()
                .find(|target| &target.occurrence == path)
                .cloned()
                .ok_or_else(|| RenderError::Invalid(format!("detail 的路径必须选自 focus：{path}")))
        })
        .collect::<Result<Vec<_>, RenderError>>()?;
    let detail_context = canonical_paths(args.detail_context)?;
    if args.detail_isolated && !detail_context.is_empty() {
        return Err(RenderError::Invalid(
            "detailIsolated 为 true 时不能再传 detailContext".into(),
        ));
    }
    if !args.detail_isolated && detail_focus.len() < 2 && detail_context.is_empty() {
        return Err(RenderError::Invalid(
            "局部配合图需多个焦点，或至少一个焦点加 detailContext 参照；单独渲染单个子装配请传 detailIsolated: true".into(),
        ));
    }
    let detail_isolated = args.detail_isolated || detail_context.is_empty();
    let hidden = canonical_paths(args.hidden)?;
    for (targets, references) in [(&focus, &context), (&detail_focus, &detail_context)] {
        for path in references {
            if targets
                .iter()
                .any(|target| within(path, &target.occurrence))
                || hidden.iter().any(|root| within(path, root))
            {
                return Err(RenderError::Invalid(
                    "参照应是可见的独立实例或包含焦点的上级装配，不能是焦点本身、其下级或已隐藏实例".into(),
                ));
            }
        }
    }
    for path in &hidden {
        if let Some(target) = focus
            .iter()
            .find(|target| within(&target.occurrence, path) || within(path, &target.occurrence))
        {
            return Err(RenderError::Invalid(format!(
                "hidden 不能隐藏焦点目标：{path} 与 {} 重叠",
                target.occurrence
            )));
        }
    }
    let (direction, view_direction) = direction_choice(
        args.direction,
        args.view_direction,
        ViewDirection::Top,
        "定位图的 direction 与 viewDirection 不能同时给出",
    )?;
    let (detail_direction, detail_view_direction) = direction_choice(
        args.detail_direction,
        args.detail_view_direction,
        ViewDirection::Isometric,
        "局部配合图的 detailDirection 与 detailViewDirection 不能同时给出",
    )?;
    let view = |subject: &str,
                targets: &[FocusTarget],
                refs: &[String],
                direction: Option<ViewDirection>,
                vector: Option<[f64; 3]>| {
        json!({
            "subject": subject, "intent": args.intent,
            "focus": targets, "context": refs, "hidden": hidden,
            "direction": direction, "viewDirection": vector, "size": args.size,
        })
    };
    let detail_subject = if detail_isolated {
        if detail_focus.len() == 1 {
            "assembly"
        } else {
            "prefab"
        }
    } else {
        "assemblyPart"
    };
    let mut subjects = subjects(json!({
        "views": [
            view("assemblyPart", &focus, &context, direction, view_direction),
            view(detail_subject, &detail_focus, &detail_context, detail_direction, detail_view_direction),
        ],
    }))?;
    subjects[0].role = Some(Role::Location);
    subjects[1].role = Some(Role::Detail);
    Ok(subjects)
}

fn canonical_paths(paths: Vec<String>) -> Result<Vec<String>, RenderError> {
    paths
        .iter()
        .map(|path| canonical_occurrence_path(path))
        .collect()
}

fn direction_choice(
    direction: Option<ViewDirection>,
    view_direction: Option<[f64; 3]>,
    default: ViewDirection,
    conflict: &str,
) -> Result<(Option<ViewDirection>, Option<[f64; 3]>), RenderError> {
    match (direction, view_direction) {
        (Some(_), Some(_)) => Err(RenderError::Invalid(conflict.into())),
        (None, Some(vector)) => Ok((None, Some(vector))),
        (Some(direction), None) => Ok((Some(direction), None)),
        (None, None) => Ok((Some(default), None)),
    }
}

impl Subject {
    pub(crate) fn checked(kind: ArtifactKind, args: Value) -> Result<Self, RenderError> {
        let (_, mut request) = request(args)?.views.remove(0);
        if matches!(kind, ArtifactKind::Prefab | ArtifactKind::Assembly)
            && request.focus.len() > 1
            && request.style != Some(RenderStyle::WhiteModel)
        {
            sop_render::group_assembly_targets(&mut request.focus);
        }
        if request.intent.chars().count() > 120 || request.intent.chars().any(char::is_control) {
            return Err(RenderError::Invalid("图名请用 120 字以内的单行文字".into()));
        }
        if request.focus.is_empty()
            || request.focus.len() + request.context.len() > MAX_LOCAL_INSTANCES
        {
            return Err(RenderError::Invalid(format!(
                "请指定焦点，每张图的焦点与参照合计不超过 {MAX_LOCAL_INSTANCES} 个实例"
            )));
        }
        match kind {
            ArtifactKind::Part if request.focus.len() != 1 || !request.context.is_empty() => {
                return Err(RenderError::Invalid(
                    "单件白模只指定一个焦点，装配参照请用 assemblyPart".into(),
                ));
            }
            ArtifactKind::Detail
                if request.purpose != ViewPurpose::Foolproof && request.framing.is_none() =>
            {
                return Err(RenderError::Invalid(
                    "局部细节需指定 framing 的 target、distance 及观察方向".into(),
                ));
            }
            ArtifactKind::AssemblyPart | ArtifactKind::AssemblyPair
                if request.context.is_empty() && request.focus.len() < 2 =>
            {
                return Err(RenderError::Invalid(
                    "请指定两个焦点，或将白模参照放进 context".into(),
                ));
            }
            _ => {}
        }
        Ok(Self {
            kind,
            request,
            role: None,
            title: None,
        })
    }

    pub(crate) fn render_export(
        self,
        renderer: &mut Renderer,
        origin: Origin<'_>,
        keep_side: bool,
        rows: &[u32],
    ) -> Result<(Value, StudioArtifact, Vec<u8>), RenderError> {
        let view = renderer.render_numbered(&self.request, keep_side, rows)?;
        if self.request.explode.is_some() {
            let ViewSource::Cad { recipe } = &view.view.source else {
                return Err(RenderError::Protocol("爆炸图缺少 CAD 配方".into()));
            };
            if !matches!(recipe.explode, Some(Explode {
                direction: Some(axis), distance: Some(distance),
            }) if distance.is_finite() && distance > 0.0 && axis != [0.0; 3])
            {
                return Err(RenderError::Protocol("爆炸图没有实际位移".into()));
            }
        }
        self.artifact(renderer, origin, view)
    }

    fn annotate(&self, meta: &mut Value) {
        meta["subject"] = json!(self.kind);
        if let Some(role) = self.role {
            meta["role"] = json!(role.as_str());
        }
    }

    pub(super) fn render(
        self,
        renderer: &mut Renderer,
        origin: Origin<'_>,
    ) -> Result<(Value, StudioArtifact, Vec<u8>), RenderError> {
        let view = renderer.render(&self.request)?;
        self.artifact(renderer, origin, view)
    }

    fn artifact(
        self,
        renderer: &mut Renderer,
        origin: Origin<'_>,
        view: RenderedView,
    ) -> Result<(Value, StudioArtifact, Vec<u8>), RenderError> {
        let request = &self.request;
        if view.png.len() as u64 > MAX_IMAGE_BYTES {
            return Err(RenderError::Invalid(
                "单张预览超过 5 MiB，请减小 size".into(),
            ));
        }
        let bounds = framing_bounds(renderer, request)?;
        let preserve_context = matches!(self.role, Some(Role::Location | Role::Fastening));
        let (mut meta, _) = metadata_with(request, &view, &bounds, preserve_context)?;
        let sources = request
            .focus
            .iter()
            .map(|v| ("焦点", &v.occurrence))
            .chain(request.context.iter().map(|v| ("参照", v)))
            .map(|(role, path)| Source {
                kind: sop_model::SourceKind::Cad,
                reference: format!("{role} {path}"),
                note: Some(origin.sha256.to_owned()),
            })
            .collect();
        let mut artifact = StudioArtifact {
            project_id: origin.project.to_owned(),
            kind: self.kind,
            title: self.title.clone().unwrap_or_else(|| match self.role {
                Some(Role::Location) => format!("整机定位 · {}", request.intent),
                Some(Role::Detail) if request.context.is_empty() => {
                    format!("独立结构 · {}", request.intent)
                }
                Some(Role::Detail) => format!("局部配合 · {}", request.intent),
                Some(Role::Fastening) => format!("紧固位置 · {}", request.intent),
                None => request.intent.clone(),
            }),
            sha256: sop_store::sha256_hex(&view.png),
            size: view.png.len() as u64,
            sources,
            warnings: view.findings.iter().map(|f| f.message.clone()).collect(),
        };
        let own = artifact.warnings.len();
        (origin.claims).mark(request, &mut artifact.title, &mut artifact.warnings)?;
        if artifact.warnings.len() > own {
            meta["title"] = json!(artifact.title);
            meta["warnings"] = json!(artifact.warnings);
        }
        self.annotate(&mut meta);
        meta["sha256"] = json!(artifact.sha256);
        Ok((meta, artifact, view.png))
    }
}

pub(super) fn group_views(
    renderer: &mut Renderer,
    origin: Origin<'_>,
    group: &Value,
) -> Result<Vec<(Value, StudioArtifact, Vec<u8>)>, RenderError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Group {
        group_id: usize,
        hosts: Vec<String>,
        example_fastener: String,
        points: Vec<[f64; 3]>,
        view_direction: [f64; 3],
        point_count: usize,
        warnings: Option<Vec<String>>,
    }
    let group = Group::deserialize(group).map_err(|e| RenderError::Protocol(e.to_string()))?;
    let point = group.points[0];
    let bounds = renderer.occurrence_bounds(&group.example_fastener)?;
    // 首点不一定在紧固件中心。以最远包围盒角点为半径，留出周围配合面。
    let radius = (0..3)
        .map(|i| {
            let to_min = (bounds.min[i] - point[i]).abs();
            let to_max = (bounds.max[i] - point[i]).abs();
            to_min.max(to_max).powi(2)
        })
        .sum::<f64>()
        .sqrt();
    let intent = format!("装配组 {}", group.group_id);
    let focus = json!([{"occurrence":group.hosts[0]}]);
    let mut context = group.hosts[1..].to_vec();
    context.push(group.example_fastener.clone());
    let mut views = subjects(json!({"views": [
        {"subject":"assemblyPart", "intent":intent, "focus":focus, "context":context},
        {
            "subject":"detail", "intent":intent,
            "focus":[{"occurrence":group.example_fastener}], "context":group.hosts,
            "viewDirection":group.view_direction,
            "framing":{"target":point, "distance":3.0 * radius / 0.8},
        },
        {
            "subject":"assembly", "intent":intent, "focus":focus, "context":group.hosts[1..],
            "viewDirection":group.view_direction,
        },
    ]}))?;
    let mut location = views.remove(0);
    let mut detail = views.remove(0);
    let mut fastening = views.remove(0);
    location.role = Some(Role::Location);
    location.title = Some(format!("装配定位 · {intent}"));
    detail.role = Some(Role::Detail);
    fastening.role = Some(Role::Fastening);
    let location = location.render(renderer, origin)?;
    let detail = detail.render(renderer, origin)?;
    let mut view = renderer.render(&fastening.request)?;
    let ViewSource::Cad { recipe } = &view.view.source else {
        return Err(RenderError::Protocol("预览没有返回 CAD 配方".into()));
    };
    let mut pixels: Vec<_> = group
        .points
        .iter()
        .filter_map(|&p| sop_render::projected_pixel(&recipe.camera, recipe.resolution, p))
        .collect();
    let projected = pixels.len();
    let outside = group.points.len() - projected;
    pixels.sort_unstable();
    pixels.dedup();
    let (png, clipped) = sop_render::mark_axes_png(&view.png, &pixels)?;
    view.png = png;
    let (mut meta, mut artifact, png) = fastening.artifact(renderer, origin, view)?;
    let mut note = String::from("红圈仅表示紧固点投影，孔位可能被遮挡，未验证可见性。");
    if group.points.len() < group.point_count {
        note.push_str(&format!(
            "共 {} 点，仅取其中 {} 点。",
            group.point_count,
            group.points.len()
        ));
    }
    if outside > 0 {
        note.push_str(&format!("{outside} 点在画外，未标注。"));
    }
    if projected > pixels.len() {
        note.push_str(&format!(
            "同像素重合，合并 {} 点。",
            projected - pixels.len()
        ));
    }
    if clipped > 0 {
        note.push_str(&format!("{clipped} 个红圈被画边裁切。"));
    }
    if let Some(warnings) = group.warnings {
        meta["groupWarnings"] = json!(warnings);
    }
    meta["markerCount"] = json!(pixels.len());
    meta["pointCount"] = json!(group.point_count);
    meta["markerNote"] = json!(note);
    artifact.warnings.push(note);
    artifact.sources.push(Source {
        kind: sop_model::SourceKind::Cad,
        reference: format!("{intent}紧固点，示例实例 {}", group.example_fastener),
        note: Some(origin.sha256.to_owned()),
    });
    let mut output = vec![location, detail, (meta, artifact, png)];
    for (meta, ..) in &mut output {
        meta["groupId"] = json!(group.group_id);
    }
    Ok(output)
}

pub(super) fn review_site(
    renderer: &mut Renderer,
    origin: Origin<'_>,
    hosts: &[String],
    point: [f64; 3],
    direction: [f64; 3],
    span_mm: f64,
) -> Result<(Value, StudioArtifact, Vec<u8>), RenderError> {
    let focus: Vec<_> = hosts
        .iter()
        .map(|path| json!({"occurrence": path}))
        .collect();
    let subject = subjects(json!({"views": [{
        "subject": "detail", "intent": "装配位置复核", "focus": focus,
        "viewDirection": direction, "framing": {"target": point, "distance": span_mm / 0.8},
    }]}))?
    .remove(0);
    let mut view = renderer.render(&subject.request)?;
    let ViewSource::Cad { recipe } = &view.view.source else {
        return Err(RenderError::Protocol("预览没有返回 CAD 配方".into()));
    };
    let pixel = sop_render::projected_pixel(&recipe.camera, recipe.resolution, point)
        .ok_or_else(|| RenderError::Protocol("孔轴位置无法投影到复核图内".into()))?;
    view.png = sop_render::mark_axis_png(&view.png, pixel)?;
    let (mut meta, mut artifact, png) = subject.artifact(renderer, origin, view)?;
    meta["marker"] = json!({"point": point, "pixel": pixel});
    meta["markerNote"] = json!("红圈仅标示孔轴线投影，不能证明孔位可见或存在漏装。");
    artifact.sources.push(Source {
        kind: sop_model::SourceKind::Cad,
        reference: format!("STEP 孔轴经过 {point:?} mm，方向 {direction:?}"),
        note: Some(origin.sha256.to_owned()),
    });
    Ok((meta, artifact, png))
}

/// 解析后的预览：单视角一项，多视角每项带对照页上的字母编号。
pub(super) struct Prepared {
    views: Vec<(&'static str, ViewRequest)>,
}

/// 解析并校验预览要求；不需要打开模型，可在占用渲染会话前调用。
pub(super) fn request(args: Value) -> Result<Prepared, RenderError> {
    let a: PreviewArgs =
        serde_json::from_value(args).map_err(|e| RenderError::Invalid(format!("参数不对：{e}")))?;
    if a.intent.trim().is_empty() {
        return Err(RenderError::Invalid(
            "intent 要写这张图让操作员看清什么".into(),
        ));
    }
    let compare = a.directions.len() + a.view_directions.len();
    if compare > 0 {
        if a.direction.is_some() || a.view_direction.is_some() {
            return Err(RenderError::Invalid(
                "directions/viewDirections 要与单视角的 direction、viewDirection 分开用".into(),
            ));
        }
        if !(2..=4).contains(&compare) {
            return Err(RenderError::Invalid("对照页要 2 到 4 个观察方向".into()));
        }
    }
    let default_size = if compare > 0 {
        SHEET_CELL_SIZE
    } else {
        DEFAULT_SIZE
    };
    let [width, height] = a.size.map_or(default_size, |s| [s.width, s.height]);
    if ![width, height]
        .iter()
        .all(|side| (MIN_SIDE..=MAX_SIDE).contains(side))
    {
        return Err(RenderError::Invalid(format!(
            "size 的宽和高须在 {MIN_SIDE} 到 {MAX_SIDE} 像素之间"
        )));
    }
    let base = ViewRequest {
        view_id: "preview".into(),
        callout_prefix: "preview_".into(),
        purpose: a.purpose,
        style: a.style,
        direction: a.direction,
        focus: a.focus,
        context: a.context,
        hidden: a.hidden,
        side: a.side.unwrap_or(Side::Front),
        intent: a.intent,
        rect: Rect {
            x: 0,
            y: 0,
            cx: panel_emu(width),
            cy: panel_emu(height),
        },
        explode: a.explode,
        section: a.section,
        view_direction: a.view_direction,
        framing: a.framing,
    };
    if compare == 0 {
        base.check()?;
        return Ok(Prepared {
            views: vec![("A", base)],
        });
    }
    let mut views = Vec::with_capacity(compare);
    for (direction, view_direction) in a
        .directions
        .into_iter()
        .map(|direction| (Some(direction), None))
        .chain(
            a.view_directions
                .into_iter()
                .map(|vector| (None, Some(vector))),
        )
    {
        let mut request = base.clone();
        request.direction = direction;
        request.view_direction = view_direction;
        request.check()?;
        views.push((SHEET_KEYS[views.len()], request));
    }
    Ok(Prepared { views })
}

/// 出一张预览或一张多视角对照页，返回元数据和 PNG。模型显示状态由 `Renderer::render` 恢复并核对。
pub(super) fn run(
    renderer: &mut Renderer,
    prepared: &Prepared,
    claims: &Claims,
) -> Result<(Value, Vec<u8>), RenderError> {
    let (mut meta, png) = shoot(renderer, prepared)?;
    // 各视角画的是同一批实例。
    let request = &prepared.views[0].1;
    let mut title = request.intent.clone();
    let mut warnings = Vec::new();
    claims.mark(request, &mut title, &mut warnings)?;
    if !warnings.is_empty() {
        meta["title"] = json!(title);
        meta["warnings"] = json!(warnings);
    }
    Ok((meta, png))
}

fn shoot(renderer: &mut Renderer, prepared: &Prepared) -> Result<(Value, Vec<u8>), RenderError> {
    // 对照页只换机位，焦点和手动取景要求相同。
    let bounds = framing_bounds(renderer, &prepared.views[0].1)?;
    if let [(_, request)] = prepared.views.as_slice() {
        let view = renderer.render(request)?;
        let (meta, _) = metadata(request, &view, &bounds)?;
        return Ok((meta, view.png));
    }
    let mut rendered = Vec::with_capacity(prepared.views.len());
    for (key, request) in &prepared.views {
        let view = renderer.render(request)?;
        let (meta, rank) = metadata(request, &view, &bounds)?;
        rendered.push((*key, meta, rank, view.png));
    }
    let keys: Vec<&str> = rendered.iter().map(|(key, ..)| *key).collect();
    let pngs: Vec<&[u8]> = rendered.iter().map(|(.., png)| png.as_slice()).collect();
    let sheet = sop_render::compose_grid(&pngs, &keys)?;
    if sheet.len() < 24 {
        return Err(RenderError::Protocol("预览拼图没有写出完整 PNG".into()));
    }
    let width = u32::from_be_bytes([sheet[16], sheet[17], sheet[18], sheet[19]]);
    let height = u32::from_be_bytes([sheet[20], sheet[21], sheet[22], sheet[23]]);
    let best = best_view(rendered.iter().map(|(key, _, rank, _)| (*key, *rank)));
    let mut views = Vec::with_capacity(rendered.len());
    for (key, mut meta, _, _) in rendered {
        meta["key"] = json!(key);
        views.push(meta);
    }
    Ok((
        json!({
            "image": {"width": width, "height": height},
            "sheet": {"columns": if keys.len() == 1 { 1 } else { 2 }, "keys": keys},
            "views": views,
            "best": best,
            "note": "对照页按 views 顺序排列，每格左上角是字母；best 只比较全部焦点都有唯一同路径画内命中的非空视图，优先无裁切风险、无遮挡和焦点占比高的视角；无候选为 null。提交前仍须按工序核对实例",
        }),
        sheet,
    ))
}

#[derive(Clone, Copy)]
struct Rank {
    crop_risk: bool,
    occluded: bool,
    metrics: RenderMetrics,
}

fn best_view<'a>(views: impl Iterator<Item = (&'a str, Option<Rank>)>) -> Option<&'a str> {
    views
        .filter_map(|(key, rank)| Some((key, rank?)))
        .max_by(|(_, a), (_, b)| {
            b.crop_risk
                .cmp(&a.crop_risk)
                .then(b.occluded.cmp(&a.occluded))
                .then_with(|| a.metrics.focus_share.total_cmp(&b.metrics.focus_share))
                .then_with(|| a.metrics.content_share.total_cmp(&b.metrics.content_share))
        })
        .map(|(key, _)| key)
}

fn framing_bounds(
    renderer: &mut Renderer,
    request: &ViewRequest,
) -> Result<Vec<CadCandidateBounds>, RenderError> {
    if request.framing.is_none() {
        return Ok(Vec::new());
    }
    request
        .focus
        .iter()
        .map(|target| renderer.occurrence_bounds(&target.occurrence))
        .collect()
}

/// 包围盒角点越界只代表裁切风险；爆炸图按配方中已经核实的位移投影。
fn bounds_outside(bounds: CadCandidateBounds, recipe: &CadRecipe) -> bool {
    let offset = match recipe.explode {
        Some(Explode {
            direction: Some(direction),
            distance: Some(distance),
        }) => direction.map(|v| v * distance),
        _ => [0.0; 3],
    };
    (0..8).any(|corner| {
        let point = [0, 1, 2].map(|i| {
            let end = if corner & (1 << i) == 0 {
                bounds.min[i]
            } else {
                bounds.max[i]
            };
            end + offset[i]
        });
        sop_render::projected_pixel(&recipe.camera, recipe.resolution, point).is_none()
    })
}

/// 面板宽或高（EMU），使 sop-render 换算出的像素恰为 `pixels`。
fn panel_emu(pixels: u32) -> i32 {
    (f64::from(pixels) * EMU_PER_PIXEL / PIXEL_DENSITY).round() as i32
}

fn metadata(
    request: &ViewRequest,
    rendered: &RenderedView,
    bounds: &[CadCandidateBounds],
) -> Result<(Value, Option<Rank>), RenderError> {
    metadata_with(request, rendered, bounds, false)
}

fn metadata_with(
    request: &ViewRequest,
    rendered: &RenderedView,
    bounds: &[CadCandidateBounds],
    preserve_context: bool,
) -> Result<(Value, Option<Rank>), RenderError> {
    let ViewSource::Cad { recipe } = &rendered.view.source else {
        return Err(RenderError::Protocol("预览没有返回 CAD 配方".into()));
    };
    let camera = &recipe.camera;
    let size = recipe.resolution;
    let pixel = |point| sop_render::projected_pixel(camera, size, point);
    let anchors = &rendered.view.anchors;

    let mut confirmed = 0;
    let mut crop_risk = false;
    let paths = request
        .focus
        .iter()
        .map(|target| canonical_occurrence_path(&target.occurrence))
        .collect::<Result<Vec<_>, _>>()?;
    let focus = request
        .focus
        .iter()
        .enumerate()
        .map(|(index, target)| -> Result<Value, RenderError> {
            let path = paths[index].as_str();
            // 父子都选中时可命中同一叶件，只能认领各自那条射线的锚点。
            let nested = paths
                .iter()
                .any(|other| other != path && (within(path, other) || within(other, path)));
            let owner = nested.then(|| request.focus_anchor_id(path)).transpose()?;
            let owned = || {
                anchors
                    .iter()
                    .filter(|a| owner.as_ref().is_none_or(|id| a.id == *id))
            };
            let mut exact = owned().filter(|a| a.occurrence_path.as_deref() == Some(path));
            let selected = match (exact.next(), exact.next()) {
                (Some(anchor), None) => Some(anchor),
                // 没有直属实体命中时，按拾取顺序取第一处画内的下级表面。
                (None, _) if rendered.metrics.visible_focus > 0 => owned().find(|a| {
                    if !a
                        .occurrence_path
                        .as_deref()
                        .is_some_and(|leaf| within(leaf, path))
                    {
                        return false;
                    }
                    let inside = pixel(a.point).is_some();
                    crop_risk |= !inside;
                    inside
                }),
                _ => None,
            };
            let hit = selected.map(|anchor| {
                let projected = pixel(anchor.point);
                confirmed += usize::from(projected.is_some());
                crop_risk |= projected.is_none();
                json!({"point":anchor.point,"pixel":projected})
            });
            let mut entry = json!({"occurrence":path,"surfaceHit":hit});
            if let Some(label) = &target.label {
                entry["label"] = json!(label);
            }
            if let Some(occlusion) = rendered.occlusions.iter().find(|item| item.focus == path) {
                entry["blockedBy"] = json!(occlusion.blockers);
            }
            if let Some(&bounds) = bounds.get(index) {
                let outside = bounds_outside(bounds, recipe);
                entry["boundsOutsideFrame"] = json!(outside);
                crop_risk |= outside;
            }
            Ok(entry)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let hits: Vec<Value> = anchors
        .iter()
        .map(|anchor| {
            json!({
                "occurrence": anchor.occurrence_path,
                "point": anchor.point,
                "pixel": pixel(anchor.point),
            })
        })
        .collect();
    let findings: Vec<Value> = rendered
        .findings
        .iter()
        .map(|f| json!({"severity": f.severity, "message": f.message, "actual": f.actual}))
        .collect();

    let metrics = rendered.metrics;
    let occluded = !rendered.occlusions.is_empty();
    let unconfirmed = confirmed != paths.len()
        || metrics.visible_focus != metrics.focus_count
        || metrics.focus_count != paths.len();
    let local = request.purpose != ViewPurpose::Overview;
    let small = local && metrics.visible_focus > 0 && metrics.focus_share < SMALL_FOCUS_SHARE;
    let blank = rendered.findings.iter().any(|f| f.id.ends_with(":blank"));
    let risks: Vec<_> = [
        (occluded, "occluded"),
        (unconfirmed, "unconfirmed"),
        (crop_risk, "possibleCrop"),
        (small, "smallFocus"),
        (blank, "blank"),
    ]
    .into_iter()
    .filter_map(|(present, code)| present.then_some(code))
    .collect();
    let rank = (!blank && !unconfirmed && confirmed > 0).then_some(Rank {
        crop_risk,
        occluded,
        metrics,
    });
    let reuse = reuse(request, recipe)?;
    let image = json!({"width": size[0], "height": size[1]});
    let retake = if risks.is_empty() {
        None
    } else {
        retake(
            request,
            rendered,
            &paths,
            &reuse,
            &image,
            risks == ["smallFocus"],
            preserve_context,
        )?
    };
    let meta = json!({
        "image": image,
        "isolated": local,
        "hasContext": !request.context.is_empty(),
        "camera": camera,
        "focus": focus,
        "anchors": hits,
        "findings": findings,
        "composition": {
            "contentShare": round_share(metrics.content_share),
            "focusShare": round_share(metrics.focus_share),
            "visibleFocus": metrics.visible_focus,
            "focusCount": metrics.focus_count,
            "confirmedFocus": confirmed,
        },
        "risks": risks,
        "retake": retake,
        "reuse": reuse,
    });
    Ok((meta, rank))
}

/// 只给下一次 cad_preview 的建议参数，不替换当前配方，也不推断复拍效果。
fn retake(
    request: &ViewRequest,
    rendered: &RenderedView,
    focus: &[String],
    reuse: &Value,
    image: &Value,
    zoom: bool,
    preserve_context: bool,
) -> Result<Option<Value>, RenderError> {
    let mut blockers = Vec::new();
    for blocker in rendered.occlusions.iter().flat_map(|item| &item.blockers) {
        let overlaps = focus
            .iter()
            .any(|path| within(path, blocker) || within(blocker, path));
        // 整机图的射线可能命中没有实例路径的实体，不能把空路径传给 hidden。
        if !blocker.is_empty()
            && !overlaps
            && !blockers.contains(blocker)
            && !(preserve_context && request.context.iter().any(|path| within(path, blocker)))
        {
            blockers.push(blocker.clone());
        }
    }
    let mut args = reuse.clone();
    args["size"] = image.clone();
    let mut hidden = Vec::new();
    for path in &request.hidden {
        let canonical = canonical_occurrence_path(path)?;
        if !focus.iter().any(|target| within(target, &canonical)) {
            hidden.push(path.clone());
        }
    }
    if hidden.len() != request.hidden.len() {
        args["hidden"] = json!(hidden);
        return Ok(Some(args));
    }
    if zoom
        && !preserve_context
        && let [hit] = rendered.view.anchors.as_slice()
        && let Some(distance) = reuse["framing"]["distance"].as_f64()
    {
        args["framing"] = json!({"target": hit.point, "distance": distance / 2.0});
        return Ok(Some(args));
    }
    // 解除手动裁切，让渲染器按焦点和剩余参照重新取景。
    if let Some(fields) = args.as_object_mut() {
        fields.remove("framing");
    }
    if !blockers.is_empty() {
        let mut context = Vec::new();
        for path in &request.context {
            if !blockers.contains(&canonical_occurrence_path(path)?) {
                context.push(path);
            }
        }
        hidden.extend(blockers);
        args["context"] = json!(context);
        args["hidden"] = json!(hidden);
    } else if zoom && !request.context.is_empty() && !preserve_context {
        args["context"] = json!([]);
    } else if request.framing.is_none() {
        if request.direction.is_none() && request.view_direction.is_none() {
            return Ok(None);
        }
        // 没有能安全移除的遮挡件时，交还自动机位选择。
        if let Some(fields) = args.as_object_mut() {
            fields.remove("direction");
            fields.remove("viewDirection");
        }
    }
    Ok(Some(args))
}

fn round_share(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// hidden 作用于整棵子树，不能隐藏焦点目标、其上级或下级。
pub(crate) fn within(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// 并入 render 的 order 再补图位即可按这次的视角正式出图。请求给过机位或观察方向时原样保留，
/// 不用实际相机反推，免得俯视极点处丢掉画面转角；图位宽高比不同，画幅不保证一致。
fn reuse(request: &ViewRequest, recipe: &CadRecipe) -> Result<Value, RenderError> {
    let camera = &recipe.camera;
    let forward = [0, 1, 2].map(|i| camera.target[i] - camera.eye[i]);
    let distance = forward.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !distance.is_finite() || distance <= 0.0 {
        return Err(RenderError::Protocol("预览相机位置与目标重合".into()));
    }
    let mut order = json!({
        "purpose": request.purpose,
        "focus": request.focus,
        "context": request.context,
        "hidden": request.hidden,
        "intent": request.intent,
        "side": request.side,
        "style": request.style,
        "direction": request.direction,
        "viewDirection": request.view_direction,
        "explode": recipe.explode,
        "section": recipe.section,
    });
    // 自动取景可能换到备选视角，按实际视线固定下来；剖视图的视线由剖切面决定，不另给。
    if request.direction.is_none() && request.view_direction.is_none() && recipe.section.is_none() {
        order["viewDirection"] = json!(forward.map(|v| v / distance));
        order["side"] = json!(Side::Front);
    }
    if !order["direction"].is_null() || !order["viewDirection"].is_null() {
        order["framing"] = json!({"target": camera.target, "distance": distance});
    }
    if let Some(fields) = order.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sop_model::{Anchor3d, Camera, LengthUnit, Projection, View};
    use sop_render::FocusOcclusion;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn args() -> Value {
        json!({
            "purpose": "localAssembly",
            "focus": [{"occurrence": "2/6"}],
            "context": ["2"],
            "intent": "看清装入位置",
        })
    }

    fn with(extra: Value) -> Value {
        let mut value = args();
        if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            base.extend(extra.clone());
        }
        value
    }

    fn invalid(args: Value) -> bool {
        matches!(request(args), Err(RenderError::Invalid(_)))
    }

    #[test]
    fn schema_is_the_render_order_without_slots() {
        let schema = schema();
        let properties = &schema["properties"];
        for gone in ["slot", "cell", "pageId"] {
            assert!(properties.get(gone).is_none(), "{gone}");
        }
        for kept in [
            "purpose",
            "focus",
            "context",
            "hidden",
            "direction",
            "viewDirection",
            "directions",
            "viewDirections",
            "framing",
            "explode",
            "section",
            "style",
            "intent",
            "size",
        ] {
            assert!(properties.get(kept).is_some(), "{kept}");
        }
        assert_eq!(properties["side"]["enum"], json!(["front", "back"]));
        assert_eq!(schema["required"], json!(["purpose", "focus", "intent"]));
        assert_eq!(schema["additionalProperties"], json!(false));
    }

    #[test]
    fn request_defaults_to_front_and_a_bounded_preview_size() -> TestResult {
        let prepared = request(args())?;
        let request = &prepared.views[0].1;
        assert_eq!(request.side, Side::Front);
        assert_eq!(request.view_id, "preview");
        assert_eq!((request.rect.x, request.rect.y), (0, 0));
        assert_eq!(rendered_pixels(request.rect.cx), DEFAULT_SIZE[0]);
        assert_eq!(rendered_pixels(request.rect.cy), DEFAULT_SIZE[1]);
        Ok(())
    }

    #[test]
    fn multiple_directions_form_a_sheet_with_four_keys() -> TestResult {
        let prepared = request(with(json!({
            "directions": ["isometric", "front", "top"],
            "viewDirections": [[0.0, 1.0, 0.0]],
        })))?;
        let keys: Vec<&str> = prepared.views.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, ["A", "B", "C", "D"]);
        assert_eq!(
            prepared.views[0].1.direction,
            Some(ViewDirection::Isometric)
        );
        assert_eq!(prepared.views[3].1.view_direction, Some([0.0, 1.0, 0.0]));
        assert_eq!(
            rendered_pixels(prepared.views[0].1.rect.cx),
            SHEET_CELL_SIZE[0]
        );
        assert_eq!(
            rendered_pixels(prepared.views[0].1.rect.cy),
            SHEET_CELL_SIZE[1]
        );
        assert!(invalid(with(json!({"directions": ["front"]}))));
        assert!(invalid(with(json!({"directions": ["front", "back"]}))));
        assert!(invalid(with(json!({
            "directions": ["front", "top"],
            "direction": "front",
        }))));
        assert!(invalid(with(json!({
            "directions": ["isometric", "front", "top", "right"],
            "viewDirections": [[0.0, 1.0, 0.0]],
        }))));
        assert!(invalid(with(json!({
            "viewDirections": [[0.0, 1.0, 0.0], [0.0, 0.0, 0.0]],
        }))));
        Ok(())
    }

    /// sop-render 的面板换算：EMU 换像素后四舍五入，长边不超过 4096。
    fn rendered_pixels(emu: i32) -> u32 {
        (f64::from(emu) / EMU_PER_PIXEL * PIXEL_DENSITY).round() as u32
    }

    #[test]
    fn every_allowed_size_renders_at_exactly_that_many_pixels() {
        for side in MIN_SIDE..=MAX_SIDE {
            assert_eq!(rendered_pixels(panel_emu(side)), side);
        }
    }

    #[test]
    fn rejects_page_binding_both_sides_and_out_of_range_requests() {
        assert!(invalid(with(json!({"pageId": "p1"}))));
        assert!(invalid(with(json!({"slot": 0}))));
        assert!(invalid(with(json!({"side": "both"}))));
        assert!(invalid(with(json!({"intent": "  "}))));
        assert!(invalid(with(
            json!({"size": {"width": MIN_SIDE - 1, "height": 600}})
        )));
        assert!(invalid(with(
            json!({"size": {"width": 800, "height": MAX_SIDE + 1}})
        )));
        assert!(invalid(with(
            json!({"direction": "front", "viewDirection": [0.0, 1.0, 0.0]})
        )));
        assert!(invalid(with(json!({
            "side": "back",
            "section": {"origin": [0.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0]},
        }))));
    }

    fn camera() -> Camera {
        Camera {
            eye: [0.0, -100.0, 0.0],
            target: [0.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            projection: Projection::Orthographic,
            scale: 50.0,
        }
    }

    fn rendered(anchors: Vec<Anchor3d>, section: Option<SectionPlane>) -> RenderedView {
        RenderedView {
            view: View {
                id: "preview".into(),
                purpose: ViewPurpose::LocalAssembly,
                source: ViewSource::Cad {
                    recipe: Box::new(CadRecipe {
                        selectors: Vec::new(),
                        camera: camera(),
                        style: None,
                        direction: None,
                        resolution: [1024, 768],
                        crop: None,
                        units: LengthUnit::Millimeter,
                        intent: "看清装入位置".into(),
                        side: Side::Front,
                        verified: Vec::new(),
                        explode: Some(Explode {
                            direction: Some([0.0, 0.0, 1.0]),
                            distance: Some(12.0),
                        }),
                        section,
                    }),
                },
                datum_id: None,
                anchors,
            },
            png: Vec::new(),
            callouts: Vec::new(),
            metrics: sop_render::RenderMetrics {
                content_share: 0.0,
                focus_share: 0.0,
                visible_focus: 0,
                focus_count: 0,
            },
            occlusions: Vec::new(),
            findings: vec![Finding {
                id: "render:preview:alternate-side".into(),
                severity: Severity::Review,
                page_id: None,
                target: FieldRef::Panel {
                    id: "preview".into(),
                },
                message: "已改从另一侧出图".into(),
                expected: None,
                actual: None,
                sources: Vec::new(),
            }],
        }
    }

    fn anchor(path: &str, point: [f64; 3]) -> Anchor3d {
        Anchor3d {
            id: format!("preview_{path}"),
            point,
            occurrence_path: Some(path.into()),
        }
    }

    #[test]
    fn no_visible_focus_does_not_infer_visibility_from_a_child() -> TestResult {
        let request = request(with(json!({
            "focus": [{"occurrence": "2"}, {"occurrence": " 3 / 1 "}],
            "context": [],
            "explode": {"direction": [0.0, 0.0, 1.0]},
        })))?;
        let request = &request.views[0].1;
        let view = rendered(
            vec![
                anchor("2/6", [5.0, 0.0, 0.0]),
                anchor("3/1", [0.0, 0.0, 0.0]),
            ],
            None,
        );
        let (meta, rank) = metadata(request, &view, &[])?;
        assert!(rank.is_none());
        assert_eq!(meta["composition"]["confirmedFocus"], 1);

        assert_eq!(
            meta["focus"][0],
            json!({"occurrence": "2", "surfaceHit": null})
        );
        assert_eq!(meta["focus"][1]["occurrence"], "3/1");
        assert_eq!(meta["focus"][1]["surfaceHit"]["pixel"], json!([512, 384]));
        assert_eq!(meta["anchors"][0]["occurrence"], "2/6");
        assert_eq!(meta["anchors"].as_array().map(Vec::len), Some(2));
        assert_eq!(meta["image"], json!({"width": 1024, "height": 768}));
        assert_eq!(meta["camera"]["eye"], json!([0.0, -100.0, 0.0]));
        assert_eq!(meta["findings"][0]["message"], "已改从另一侧出图");
        Ok(())
    }

    #[test]
    fn blocked_focus_lists_the_occurrences_in_front() -> TestResult {
        let prepared = request(args())?;
        let mut view = rendered(Vec::new(), None);
        view.occlusions.push(FocusOcclusion {
            focus: "2/6".into(),
            blockers: vec!["2/3".into(), "2/4".into()],
        });
        let (meta, _) = metadata(&prepared.views[0].1, &view, &[])?;
        assert_eq!(meta["focus"][0]["blockedBy"], json!(["2/3", "2/4"]));
        assert_eq!(meta["focus"][0]["surfaceHit"], Value::Null);
        Ok(())
    }

    fn visible(share: f64) -> RenderedView {
        let mut view = rendered(vec![anchor("2/6", [3.0, 0.0, 1.0])], None);
        view.findings.clear();
        if let ViewSource::Cad { recipe } = &mut view.view.source {
            recipe.explode = None;
        }
        view.metrics = RenderMetrics {
            content_share: 0.3,
            focus_share: share,
            visible_focus: 1,
            focus_count: 1,
        };
        view
    }

    #[test]
    fn retake_restores_a_hidden_focus_ancestor_but_not_unrelated_paths() -> TestResult {
        let prepared = request(with(json!({
            "focus":[{"occurrence":"2/6"}], "hidden":[" 02 ","20"], "direction":"front"
        })))?;
        let mut view = visible(0.0);
        view.view.anchors.clear();
        view.metrics.visible_focus = 0;
        let (meta, _) = metadata(&prepared.views[0].1, &view, &[])?;
        let retry = request(meta["retake"].clone())?;
        assert_eq!(retry.views[0].1.hidden, ["20"]);
        assert_eq!(meta["reuse"]["hidden"], json!([" 02 ", "20"]));
        Ok(())
    }

    #[test]
    fn retake_hides_only_blockers_outside_the_focus_subtrees() -> TestResult {
        let prepared = request(with(json!({
            "focus": [{"occurrence":"2/6"}, {"occurrence":" 2 / 30 "}, {"occurrence":"4/5"}],
            "context": [" 2 / 03 ", "2/31", "5/3", "2"],
            "hidden": ["9"], "directions": ["front", "top"],
        })))?;
        let mut view = visible(0.2);
        if let ViewSource::Cad { recipe } = &mut view.view.source {
            recipe.resolution = SHEET_CELL_SIZE;
        }
        view.metrics.focus_count = 3;
        view.occlusions = vec![
            FocusOcclusion {
                focus: "2/6".into(),
                blockers: vec!["2/3".into(), "2/30".into(), "4".into()],
            },
            FocusOcclusion {
                focus: "4/5".into(),
                blockers: vec!["2/3".into(), "2/30/1".into()],
            },
        ];
        let (meta, rank) = metadata(&prepared.views[1].1, &view, &[])?;
        assert!(rank.is_none());
        assert_eq!(meta["risks"], json!(["occluded", "unconfirmed"]));
        assert_eq!(meta["reuse"]["hidden"], json!(["9"]));
        assert_eq!(
            meta["reuse"]["context"],
            json!([" 2 / 03 ", "2/31", "5/3", "2"])
        );
        let retry = request(meta["retake"].clone())?;
        assert_eq!(retry.views.len(), 1);
        let retry = &retry.views[0].1;
        assert_eq!(retry.direction, Some(ViewDirection::Top));
        assert_eq!(retry.rect, prepared.views[1].1.rect);
        assert_eq!(retry.focus, prepared.views[1].1.focus);
        assert_eq!(retry.hidden, ["9", "2/3"]);
        assert_eq!(retry.context, ["2/31", "5/3", "2"]);
        assert!(retry.framing.is_none());
        Ok(())
    }

    #[test]
    fn gallery_small_focus_suggests_a_closer_preview_not_a_gallery_write() -> TestResult {
        let gallery = subjects(json!({"views":[{
            "subject":"assemblyPart", "intent":"装入位置", "focus":[{"occurrence":"2/6"}],
            "context":["2"], "viewDirection":[0.0, 1.0, 0.0],
        }]}))?;
        let input = &gallery[0].request;
        let (meta, _) = metadata(input, &visible(0.04999), &[])?;
        assert_eq!(meta["risks"], json!(["smallFocus"]));
        assert_eq!(meta["reuse"]["framing"]["distance"], 100.0);
        let retry = request(meta["retake"].clone())?;
        let retry = &retry.views[0].1;
        assert_eq!(retry.style, Some(RenderStyle::AccentModel));
        assert_eq!(retry.view_direction, input.view_direction);
        let frame = retry.framing.ok_or("缺少复拍取景")?;
        assert_eq!(frame.target, [3.0, 0.0, 1.0]);
        assert_eq!(frame.distance, 50.0);
        let (normal, rank) = metadata(input, &visible(0.05), &[])?;
        assert!(rank.is_some());
        assert_eq!(normal["risks"], json!([]));
        assert!(normal["retake"].is_null());
        Ok(())
    }

    #[test]
    fn manual_frame_checks_moved_bounds_and_suggests_auto_fit() -> TestResult {
        let prepared = request(with(json!({
            "direction":"front", "framing":{"target":[0,0,0], "distance":100},
            "explode":{"direction":[0,0,1], "distance":12},
        })))?;
        let input = &prepared.views[0].1;
        let bounds = CadCandidateBounds {
            min: [0.0, 0.0, -12.0],
            max: [4.0, 2.0, 15.0],
        };
        let mut view = visible(0.8);
        if let ViewSource::Cad { recipe } = &mut view.view.source {
            recipe.explode = input.explode;
        }
        let (meta, cropped) = metadata(input, &view, &[bounds])?;
        assert_eq!(meta["focus"][0]["boundsOutsideFrame"], true);
        assert_eq!(meta["risks"], json!(["possibleCrop"]));
        let retry = request(meta["retake"].clone())?;
        assert!(retry.views[0].1.framing.is_none());
        assert_eq!(retry.views[0].1.explode, input.explode);
        let inside = CadCandidateBounds {
            max: [4.0, 2.0, 5.0],
            ..bounds
        };
        view.metrics.focus_share = 0.1;
        let (normal, clear) = metadata(input, &view, &[inside])?;
        assert_eq!(normal["focus"][0]["boundsOutsideFrame"], false);
        assert_eq!(
            best_view([("A", cropped), ("B", clear)].into_iter()),
            Some("B")
        );
        Ok(())
    }

    #[test]
    fn recommendation_needs_in_frame_evidence_not_just_high_shares() -> TestResult {
        let prepared = request(with(json!({"directions": ["top", "front"]})))?;
        let input = &prepared.views[0].1;
        let mut view = visible(0.9);
        view.view.anchors = vec![anchor("2/66/1", [0.0; 3])];
        let (meta, sibling) = metadata(input, &view, &[])?;
        assert_eq!(meta["risks"], json!(["unconfirmed"]));
        let retry = request(meta["retake"].clone())?;
        assert!(retry.views[0].1.direction.is_none());
        assert!(retry.views[0].1.view_direction.is_none());
        view.view.anchors = vec![anchor("2/6", [100.0; 3])];
        let (_, outside) = metadata(input, &view, &[])?;
        let mut blank = visible(0.8);
        blank.findings = rendered(Vec::new(), None).findings;
        blank.findings[0].id = "render:preview:blank".into();
        let (_, empty) = metadata(input, &blank, &[])?;
        let missing = [("A", sibling), ("B", outside), ("C", empty)];
        assert_eq!(best_view(missing.into_iter()), None);
        let (_, clear) = metadata(input, &visible(0.1), &[])?;
        let mut blocked = visible(0.7);
        blocked.occlusions.push(FocusOcclusion {
            focus: "2/6".into(),
            blockers: vec!["2/3".into()],
        });
        let (_, partial) = metadata(input, &blocked, &[])?;
        assert_eq!(
            best_view([("A", clear), ("B", partial)].into_iter()),
            Some("A")
        );
        Ok(())
    }

    #[test]
    fn overview_has_no_focus_share_estimate_and_no_best_without_targets() -> TestResult {
        let empty = request(with(json!({
            "purpose":"overview", "focus":[], "context":[],
            "viewDirections":[[0,1,0], [1,0,0]],
        })))?;
        let mut view = visible(0.0);
        view.view.anchors.clear();
        view.metrics.visible_focus = 0;
        view.metrics.focus_count = 0;
        let (meta, rank) = metadata(&empty.views[0].1, &view, &[])?;
        assert!(rank.is_none());
        assert_eq!(meta["risks"], json!([]));
        assert!(meta["retake"].is_null());

        let overview = request(with(json!({"purpose":"overview"})))?;
        let (meta, _) = metadata(&overview.views[0].1, &visible(0.0), &[])?;
        assert_eq!(meta["risks"], json!([]));
        Ok(())
    }

    #[test]
    fn subassembly_uses_first_visible_leaf_but_prefers_an_exact_hit() -> TestResult {
        for purpose in ["localAssembly", "foolproof"] {
            let prepared = request(with(json!({"purpose":purpose})))?;
            let input = &prepared.views[0].1;
            let mut view = visible(0.4);
            view.view.anchors = vec![
                anchor("2/66", [1., 0., 0.]),
                anchor("2/6/8", [2., 0., 0.]),
                anchor("2/6/9/1", [3., 0., 0.]),
            ];
            let (meta, rank) = metadata(input, &view, &[])?;
            assert!(rank.is_some(), "{meta}");
            assert_eq!(meta["composition"]["confirmedFocus"], 1);
            assert_eq!(meta["focus"][0]["occurrence"], "2/6");
            assert_eq!(meta["focus"][0]["surfaceHit"]["point"], json!([2., 0., 0.]));
            assert_eq!(meta["anchors"][1]["occurrence"], "2/6/8");
            view.view.anchors.push(anchor("2/6", [0.; 3]));
            let (exact, _) = metadata(input, &view, &[])?;
            assert_eq!(exact["focus"][0]["surfaceHit"]["pixel"], json!([512, 384]));
            view.view.anchors.push(anchor("2/6", [1.; 3]));
            let (ambiguous, _) = metadata(input, &view, &[])?;
            assert!(ambiguous["focus"][0]["surfaceHit"].is_null());
        }
        Ok(())
    }

    #[test]
    fn cropped_or_blocked_descendants_keep_their_risks() -> TestResult {
        let prepared = request(args())?;
        let input = &prepared.views[0].1;
        let mut view = visible(0.4);
        view.view.anchors = vec![anchor("2/6/4", [100.; 3])];
        view.occlusions.push(FocusOcclusion {
            focus: "2/6".into(),
            blockers: vec!["2/66".into()],
        });
        let (outside, rank) = metadata(input, &view, &[])?;
        assert!(rank.is_none());
        assert!(outside["focus"][0]["surfaceHit"].is_null());
        assert_eq!(
            outside["risks"],
            json!(["occluded", "unconfirmed", "possibleCrop"])
        );
        view.view.anchors.push(anchor("2/6/9", [0.; 3]));
        let (part, _) = metadata(input, &view, &[])?;
        assert_eq!(part["composition"]["confirmedFocus"], 1);
        assert_eq!(part["focus"][0]["blockedBy"], json!(["2/66"]));
        assert_eq!(part["risks"], json!(["occluded", "possibleCrop"]));
        Ok(())
    }

    #[test]
    fn a_parent_cannot_borrow_a_childs_anchor_when_both_are_selected() -> TestResult {
        let prepared = request(with(
            json!({"focus":[{"occurrence":"2/6"},{"occurrence":"2/6/1"}]}),
        ))?;
        let input = &prepared.views[0].1;
        let mut view = visible(0.4);
        view.metrics.focus_count = 2;
        let mut leaf = anchor("2/6/1", [0.; 3]);
        leaf.id = input.focus_anchor_id("2/6/1")?;
        view.view.anchors = vec![leaf.clone()];
        let (one, _) = metadata(input, &view, &[])?;
        assert!(one["focus"][0]["surfaceHit"].is_null());
        assert_eq!(one["composition"]["confirmedFocus"], 1);
        assert_eq!(one["risks"], json!(["unconfirmed"]));
        leaf.id = input.focus_anchor_id("2/6")?;
        view.view.anchors.push(leaf);
        view.metrics.visible_focus = 2;
        let (both, _) = metadata(input, &view, &[])?;
        assert_eq!(both["composition"]["confirmedFocus"], 2);
        assert_eq!(both["risks"], json!([]));
        Ok(())
    }

    #[test]
    fn duplicate_exact_anchors_stay_unconfirmed() -> TestResult {
        let request = request(args())?;
        let request = &request.views[0].1;
        let view = rendered(
            vec![
                anchor("2/6", [0.0, 0.0, 0.0]),
                anchor("2/6", [1.0, 0.0, 0.0]),
            ],
            None,
        );
        let (meta, rank) = metadata(request, &view, &[])?;
        assert_eq!(meta["focus"][0]["surfaceHit"], Value::Null);
        assert!(rank.is_none());
        Ok(())
    }

    #[test]
    fn automatic_view_is_pinned_to_the_actual_sight_line() -> TestResult {
        let prepared = request(with(json!({"side": "back"})))?;
        let (meta, _) = metadata(&prepared.views[0].1, &rendered(Vec::new(), None), &[])?;
        let reuse = &meta["reuse"];
        assert_eq!(reuse["viewDirection"], json!([0.0, 1.0, 0.0]));
        assert_eq!(reuse["side"], "front");
        assert_eq!(
            reuse["framing"],
            json!({"target": [0.0, 0.0, 0.0], "distance": 100.0})
        );
        assert_eq!(
            reuse["explode"],
            json!({"direction": [0.0, 0.0, 1.0], "distance": 12.0})
        );
        assert_eq!(reuse["focus"], json!([{"occurrence": "2/6"}]));
        for gone in ["slot", "cell", "pageId", "direction", "section"] {
            assert!(reuse.get(gone).is_none(), "{gone}");
        }
        Ok(())
    }

    #[test]
    fn requested_direction_is_kept_instead_of_the_derived_sight_line() -> TestResult {
        let prepared = request(with(json!({"direction": "top", "side": "back"})))?;
        let (meta, _) = metadata(&prepared.views[0].1, &rendered(Vec::new(), None), &[])?;
        let reuse = &meta["reuse"];
        assert_eq!(reuse["direction"], "top");
        assert_eq!(reuse["side"], "back");
        assert!(reuse.get("viewDirection").is_none());
        assert_eq!(reuse["framing"]["distance"], json!(100.0));
        Ok(())
    }

    #[test]
    fn section_view_keeps_its_plane_and_no_sight_line() -> TestResult {
        let plane = SectionPlane {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, -1.0, 0.0],
        };
        let prepared = request(with(json!({"section": plane})))?;
        let view = rendered(Vec::new(), Some(plane));
        let (meta, _) = metadata(&prepared.views[0].1, &view, &[])?;
        let reuse = &meta["reuse"];
        assert_eq!(reuse["section"]["normal"], json!([0.0, -1.0, 0.0]));
        assert!(reuse.get("viewDirection").is_none());
        assert!(reuse.get("framing").is_none());
        Ok(())
    }

    fn assembly_args() -> Value {
        json!({
            "focus": [
                {"occurrence": " 2 / 6 ", "label": "密封圈"},
                {"occurrence": "3/1", "label": "盖板"},
            ],
            "context": [" 1 / 2 "],
            "detail": [" 2 / 6 "],
            "detailContext": [" 2 / 7 "],
            "intent": "看清装入位置和配合",
        })
    }

    fn invalid_assembly(args: Value) -> bool {
        matches!(assembly_subjects(args), Err(RenderError::Invalid(_)))
    }

    #[test]
    fn assembly_schema_lists_pair_fields_and_required_refs() {
        let schema = assembly_schema();
        let properties = &schema["properties"];
        for kept in [
            "focus",
            "context",
            "detail",
            "detailContext",
            "direction",
            "viewDirection",
            "detailDirection",
            "detailViewDirection",
            "hidden",
            "size",
            "intent",
        ] {
            assert!(properties.get(kept).is_some(), "{kept}");
        }
        assert_eq!(
            schema["required"],
            json!(["focus", "context", "detail", "intent"])
        );
        assert_eq!(schema["additionalProperties"], json!(false));
        assert_eq!(properties["context"]["minItems"], json!(1));
        assert_eq!(properties["detail"]["minItems"], json!(1));
        assert_eq!(properties["viewDirection"]["minItems"], json!(3));
    }

    #[test]
    fn assembly_pair_canonicalizes_paths_and_defaults_directions() -> TestResult {
        let subjects = assembly_subjects(assembly_args())?;
        assert_eq!(subjects.len(), 2);
        let location = &subjects[0];
        assert_eq!(location.kind, ArtifactKind::AssemblyPart);
        assert_eq!(location.role, Some(Role::Location));
        assert_eq!(location.request.purpose, ViewPurpose::LocalAssembly);
        assert_eq!(location.request.style, Some(RenderStyle::AccentModel));
        assert_eq!(location.request.direction, Some(ViewDirection::Top));
        assert_eq!(location.request.view_direction, None);
        assert_eq!(location.request.intent, "看清装入位置和配合");
        assert_eq!(
            location.request.focus,
            vec![
                FocusTarget {
                    occurrence: "2/6".into(),
                    label: Some("1:密封圈".into()),
                },
                FocusTarget {
                    occurrence: "3/1".into(),
                    label: Some("2:盖板".into()),
                },
            ]
        );
        assert_eq!(location.request.context, ["1/2"]);
        assert!(location.request.hidden.is_empty());
        assert_eq!(rendered_pixels(location.request.rect.cx), DEFAULT_SIZE[0]);

        let detail = &subjects[1];
        assert_eq!(detail.kind, ArtifactKind::AssemblyPart);
        assert_eq!(detail.role, Some(Role::Detail));
        assert_eq!(detail.request.purpose, ViewPurpose::LocalAssembly);
        assert_eq!(detail.request.style, Some(RenderStyle::AccentModel));
        assert_eq!(detail.request.direction, Some(ViewDirection::Isometric));
        assert_eq!(detail.request.view_direction, None);
        assert_eq!(
            detail.request.focus,
            vec![FocusTarget {
                occurrence: "2/6".into(),
                label: Some("1:密封圈".into()),
            }]
        );
        assert_eq!(detail.request.context, ["2/7"]);
        assert_eq!(rendered_pixels(detail.request.rect.cy), DEFAULT_SIZE[1]);
        Ok(())
    }

    #[test]
    fn assembly_detail_keeps_the_second_groups_color_and_reserves_explicit_colors() -> TestResult {
        let mut args = assembly_args();
        args["detail"] = json!(["3/1"]);
        let views = assembly_subjects(args.clone())?;
        assert_eq!(views[0].request.focus[1], views[1].request.focus[0]);
        assert_eq!(views[1].request.focus[0].label.as_deref(), Some("2:盖板"));
        args["focus"][1]["label"] = json!("1:盖板");
        let views = assembly_subjects(args)?;
        assert_eq!(views[0].request.focus[0].label.as_deref(), Some("2:密封圈"));
        assert_eq!(views[1].request.focus[0].label.as_deref(), Some("1:盖板"));
        Ok(())
    }

    #[test]
    fn assembly_custom_directions_and_vectors_override_defaults() -> TestResult {
        let subjects = assembly_subjects(json!({
            "focus": [{"occurrence": "2/6"}, {"occurrence": "3/1", "label": "盖板"}],
            "context": ["1"],
            "detail": ["3/1", "2/6"],
            "direction": "right",
            "detailDirection": "front",
            "hidden": [" 9 / 2 "],
            "size": {"width": 800, "height": 600},
            "intent": "看清装配",
        }))?;
        assert_eq!(subjects[0].request.direction, Some(ViewDirection::Right));
        assert_eq!(subjects[1].request.direction, Some(ViewDirection::Front));
        assert!(subjects[1].request.context.is_empty());
        assert_eq!(
            subjects[1]
                .request
                .focus
                .iter()
                .map(|target| (target.occurrence.as_str(), target.label.as_deref()))
                .collect::<Vec<_>>(),
            [("3/1", Some("2:盖板")), ("2/6", Some("1:2/6"))]
        );
        assert_eq!(subjects[0].request.hidden, ["9/2"]);
        assert_eq!(subjects[1].request.hidden, ["9/2"]);
        assert_eq!(rendered_pixels(subjects[0].request.rect.cx), 800);
        assert_eq!(rendered_pixels(subjects[1].request.rect.cy), 600);

        let subjects = assembly_subjects(json!({
            "focus": [{"occurrence": "2/6"}, {"occurrence": "3/1"}],
            "context": ["1"],
            "detail": ["2/6"],
            "detailContext": ["3/1"],
            "viewDirection": [0.0, -1.0, 0.0],
            "detailViewDirection": [1.0, 0.0, 0.0],
            "intent": "看清开口",
        }))?;
        assert_eq!(subjects[0].request.direction, None);
        assert_eq!(subjects[0].request.view_direction, Some([0.0, -1.0, 0.0]));
        assert_eq!(subjects[1].request.direction, None);
        assert_eq!(subjects[1].request.view_direction, Some([1.0, 0.0, 0.0]));

        for conflict in [
            json!({"direction": "top", "viewDirection": [0.0, 1.0, 0.0]}),
            json!({"detailDirection": "top", "detailViewDirection": [0.0, 1.0, 0.0]}),
            json!({"viewDirection": [0.0, 0.0, 0.0]}),
            json!({"detailViewDirection": [0.0, 0.0, 0.0]}),
        ] {
            let mut args = assembly_args();
            args.as_object_mut()
                .ok_or("参数不是对象")?
                .extend(conflict.as_object().cloned().unwrap_or_default());
            assert!(invalid_assembly(args), "{conflict}");
        }
        Ok(())
    }

    #[test]
    fn assembly_requires_reference_detail_subset_and_unhidden_targets() {
        let invalid: Vec<Value> = vec![
            json!({"focus": [{"occurrence": "2/6"}], "detail": ["2/6"], "intent": "缺少整机参照"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": [], "detail": ["2/6"], "intent": "空参照"}),
            json!({"focus": [], "context": ["1"], "detail": ["2/6"], "intent": "空焦点"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": ["1"], "detail": [], "intent": "空局部"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": ["1"], "detail": ["9/9"], "intent": "局部不在焦点中"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": ["1"], "detail": ["2/6"], "intent": "单焦点无局部参照"}),
            json!({"focus": [{"occurrence":"2/6"}], "context":["1"], "detail":["2/6"], "detailContext":["2/06"], "intent":"自身不是参照"}),
            json!({"focus": [{"occurrence":"2/6"}], "context":["1/3"], "detail":["2/6"], "detailContext":["2/7"], "hidden":["1"], "intent":"参照已隐藏"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": ["1"], "detail": ["2/6"], "detailContext": ["2/7"], "hidden": ["2"], "intent": "隐藏焦点上级"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": ["1"], "detail": ["2/6"], "detailContext": ["2/7"], "hidden": ["2/6"], "intent": "隐藏焦点"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": ["1"], "detail": ["2/6"], "detailContext": ["2/7"], "hidden": ["2/6/1"], "intent": "隐藏焦点下级"}),
            json!({"focus": [{"occurrence": "2/6"}, {"occurrence": " 2 / 6 "}], "context": ["1"], "detail": ["2/6"], "intent": "重复焦点"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": ["1"], "detail": ["2/6"], "detailContext": ["2/7"], "extra": true, "intent": "未知字段"}),
            json!({"focus": [{"occurrence": "2/6"}], "context": ["1"], "detail": ["2/6"], "detailContext": ["2/7"], "intent": "  "}),
        ];
        for args in invalid {
            assert!(invalid_assembly(args));
        }

        let single_with_reference = json!({
            "focus": [{"occurrence": "2/6", "label": "密封圈"}],
            "context": ["1"],
            "detail": ["2/6"],
            "detailContext": ["2/7"],
            "hidden": ["2/60"],
            "intent": "单件加局部参照",
        });
        assert!(assembly_subjects(single_with_reference).is_ok());
    }

    #[test]
    fn assembly_metadata_keeps_role_labels_and_location_context() -> TestResult {
        let subjects = assembly_subjects(json!({
            "focus": [{"occurrence": "2/6", "label": "密封圈"}],
            "context": ["1"],
            "detail": ["2/6"],
            "detailContext": ["2/7"],
            "intent": "看清装入位置",
        }))?;
        let (location, detail) = (&subjects[0], &subjects[1]);
        let (meta, _) = metadata_with(&location.request, &visible(0.04999), &[], true)?;
        assert_eq!(meta["focus"][0]["label"], json!("1:密封圈"));
        assert_eq!(meta["risks"], json!(["smallFocus"]));
        assert_eq!(meta["reuse"]["context"], json!(["1"]));
        let retry = meta["retake"].as_object().ok_or("缺少复拍建议")?;
        assert_eq!(retry["context"], json!(["1"]));
        assert!(retry.get("framing").is_none());
        assert!(retry.get("direction").is_none());
        let mut location_meta = meta;
        location.annotate(&mut location_meta);
        assert_eq!(location_meta["subject"], json!(ArtifactKind::AssemblyPart));
        assert_eq!(location_meta["role"], json!("location"));
        assert_eq!(location_meta["risks"], json!(["smallFocus"]));
        assert!(location_meta.get("retake").is_some());
        assert!(location_meta.get("reuse").is_some());

        let (meta, _) = metadata(&detail.request, &visible(0.5), &[])?;
        assert_eq!(meta["focus"][0]["label"], json!("1:密封圈"));
        let mut detail_meta = meta;
        detail.annotate(&mut detail_meta);
        assert_eq!(detail_meta["role"], json!("detail"));
        assert!(detail_meta.get("risks").is_some());
        assert!(detail_meta.get("retake").is_some());
        assert!(detail_meta.get("reuse").is_some());
        assert_eq!(detail_meta["isolated"], json!(true));
        assert_eq!(detail_meta["hasContext"], json!(true));
        Ok(())
    }

    #[test]
    fn assembly_supports_isolated_composite_or_subassembly_detail_view() -> TestResult {
        // 多小件复合结构：detailContext 为空时产出无背景独立预装结构图
        let multi = assembly_subjects(json!({
            "focus": [
                {"occurrence": "2/6", "label": "支架"},
                {"occurrence": "2/7", "label": "螺钉"},
            ],
            "context": ["1"],
            "detail": ["2/6", "2/7"],
            "intent": "支架复合结构独立展示",
        }))?;
        assert_eq!(multi[1].kind, ArtifactKind::Prefab);
        assert!(multi[1].request.context.is_empty());
        let (meta, _) = metadata(&multi[1].request, &visible(0.5), &[])?;
        assert_eq!(meta["isolated"], json!(true));
        assert_eq!(meta["hasContext"], json!(false));

        // 单子装配节点：显式 detailIsolated: true 时无需 detailContext
        let single_sub = assembly_subjects(json!({
            "focus": [{"occurrence": "2/4", "label": "支架组件"}],
            "context": ["1"],
            "detail": ["2/4"],
            "detailIsolated": true,
            "intent": "支架组件独立展示",
        }))?;
        assert_eq!(single_sub[1].kind, ArtifactKind::Assembly);
        assert!(single_sub[1].request.context.is_empty());

        // detailIsolated 与 detailContext 冲突被拒
        assert!(invalid_assembly(json!({
            "focus": [{"occurrence": "2/4", "label": "支架组件"}],
            "context": ["1"],
            "detail": ["2/4"],
            "detailContext": ["1/9"],
            "detailIsolated": true,
            "intent": "冲突参数",
        })));
        Ok(())
    }
}
