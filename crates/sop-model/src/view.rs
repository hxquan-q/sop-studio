use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Source;

/// 当前未答复的 Studio 选件问题在现有三维模型上的只读核对信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CadCandidatePreview {
    pub question_id: String,
    pub project_id: String,
    pub page_id: String,
    pub operation_id: String,
    pub material_seq: u32,
    /// 与查看器当前模型对应的 STEP SHA-256。
    pub step: String,
    /// 与查看器一致的项目相对 GLB 路径；不能用于确认选件。
    pub model: String,
    pub candidates: Vec<CadPreviewCandidate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CadPreviewCandidate {
    /// SolidCraft 的完整规范装配实例路径，不是名称、零件定义或序号。
    pub occurrence: String,
    pub bounds: CadCandidateBounds,
}

/// SolidCraft 世界坐标的轴对齐包围盒，单位毫米，Z 轴朝上；不表示精确轮廓或可见性。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CadCandidateBounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// 一张图的来源与用途。页面上的图通过视图找到它是怎么来的、能否重出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct View {
    pub id: String,
    pub purpose: ViewPurpose,
    pub source: ViewSource,
    /// 坐标基准，局部坐标的配方使用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datum_id: Option<String>,
    /// 标注可以指向的三维点。
    pub anchors: Vec<Anchor3d>,
}

/// 这张图要让操作员看清什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ViewPurpose {
    /// 整机概览。
    Overview,
    /// 本工序装入零件的局部装配。
    LocalAssembly,
    /// 防止装反、装错的对照。
    Foolproof,
    /// 逐孔位的装配位置。
    PerHole,
    /// 接线。
    Wiring,
}

/// 图的来源。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum ViewSource {
    /// 由三维模型按配方渲染，可重出。配方比其余来源大得多，装箱存放；JSON 形状不变。
    Cad { recipe: Box<CadRecipe> },
    /// 沿用历史文件中的图，缺少重出所需的参数。
    Historical { asset: String, reason: String },
    /// 由图卡模板填值生成，不经过三维模型。
    FigureCard {
        template: String,
        values: BTreeMap<String, String>,
    },
    /// 固定插图，如工装照片。
    FixedAsset { asset: String },
}

/// 从三维模型重出一张图所需的全部参数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct CadRecipe {
    /// 参与渲染的装配实例及其角色。
    pub selectors: Vec<Selector>,
    pub camera: Camera,
    /// 显式外观；不填时沿用按用途与实例选择的既有配色。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<RenderStyle>,
    /// 显式机位；不填时使用自动取景与可见面优化。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<ViewDirection>,
    /// 输出图片的宽和高，单位像素。
    pub resolution: [u32; 2],
    /// 渲染后裁切的区域，单位像素。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<PixelRect>,
    pub units: LengthUnit,
    /// 这张图要表达的工艺意图，如“抽头片压在谐振柱底部”。
    pub intent: String,
    pub side: Side,
    /// 已核对过这张图的依据。
    pub verified: Vec<Source>,
    /// 爆炸图实际用到的位移：单位方向和距离。视图的锚点是移开后的位置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explode: Option<Explode>,
    /// 剖视图的剖切平面，法向为单位向量。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<SectionPlane>,
}

/// SolidCraft 出图用的受控外观。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RenderStyle {
    /// 浅灰白的工程白模，只适用于隔离的局部图。参照件总是浅灰白；没有参照件时焦点件也是，
    /// 带参照件时焦点件仍按组件着色以便辨认。
    WhiteModel,
    /// 强调色局部白模，只适用于隔离的局部图。参照件始终是浅灰白工程白模；焦点件单个也按
    /// 工程色着色，多个焦点按明确的选择项分组配色，子装配内区分实体并突出主要件。组件定义
    /// 被焦点与参照或不同焦点组共享时保留白模并给出待核项。
    AccentModel,
}

/// STEP 全局坐标下的正交机位。背面沿相反方向观察。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ViewDirection {
    Isometric,
    Front,
    Top,
    Right,
}

/// 按装配实例路径选中的零件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Selector {
    pub occurrence_path: String,
    pub role: SelectorRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SelectorRole {
    /// 本工序装入的零件，突出显示。
    Focus,
    /// 帮助定位的周边零件。
    Context,
    /// 遮挡视线、需要隐藏的零件。
    Hidden,
}

/// 搭配 direction 或 viewDirection 固定正交画幅。target 为 STEP 世界坐标中的画面中心，
/// distance 为相机到中心的距离，单位均为毫米；可见高度是距离的 0.8 倍。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Framing {
    pub target: [f64; 3],
    pub distance: f64,
}

/// 相机，坐标单位见配方的 `units`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Camera {
    pub eye: [f64; 3],
    pub target: [f64; 3],
    pub up: [f64; 3],
    pub projection: Projection,
    /// 正交投影时视口高度对应的长度；透视投影时是竖直视场角，单位度。
    pub scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Projection {
    Orthographic,
    Perspective,
}

/// 图片上的矩形，单位像素，原点在左上角。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LengthUnit {
    Millimeter,
    Inch,
}

/// 从产品的哪一面看。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Side {
    Front,
    Back,
    /// 双面工序，正反各出一张。
    Both,
}

/// 爆炸图：出图前把焦点件沿同一方向临时移开，出图后复原。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Explode {
    /// 世界坐标中的移动方向，按单位向量使用。不填时从参照件包围盒中心指向焦点件包围盒中心；
    /// 以后可填由孔轴、配合轴算出的装配方向。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<[f64; 3]>,
    /// 移开的距离，单位毫米。不填时取焦点件中最大的包围盒对角线长。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<f64>,
}

/// 剖视图的剖切平面，世界坐标，单位毫米。法向一侧的材料不显示。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SectionPlane {
    /// 平面上的一点。
    pub origin: [f64; 3],
    /// 指向被剖掉的一侧。
    pub normal: [f64; 3],
}

/// 三维锚点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, optional_fields)]
pub struct Anchor3d {
    pub id: String,
    pub point: [f64; 3],
    /// 锚点所在的装配实例。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence_path: Option<String>,
}

/// 局部坐标基准面，用来对齐不同来源的模型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CoordinateDatum {
    pub id: String,
    /// 基准改动时递增，配方记录所用的版本。
    pub version: u32,
    pub name: String,
    pub origin: [f64; 3],
    /// 基准面的法向。
    pub normal: [f64; 3],
    pub basis: Source,
}
