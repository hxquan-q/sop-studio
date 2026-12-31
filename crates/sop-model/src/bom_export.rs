//! `sop bom export` 的出图计划，不是项目或对话中的持久化数据。

use serde::{Deserialize, Deserializer, Serialize};
use ts_rs::TS;

use crate::{Explode, Framing, RenderStyle, SectionPlane, Side, ViewDirection};

/// 一次出图的有序视图列表。查看器图单须通过 source 保留原件和选件依据。
/// 普通图单省略 source 时按项目当前认定核对选件。
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct BomExportPlan {
    #[serde(default, deserialize_with = "present")]
    pub source: Option<BomExportSource>,
    pub views: Vec<BomExportView>,
}

/// step_sha256 和 bom_sha256 分别取自 STEP 和生产 BOM 原件。
/// selection_sha256 绑定所选 BOM 行、料号、实例路径和完整名称链。
/// transform_sha256 用于和 SolidCraft 当前装配的完整放置记录核对安装变换。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct BomExportSource {
    pub step_sha256: String,
    pub bom_sha256: String,
    pub selection_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform_sha256: Option<String>,
}

/// 出图的用途，决定取景、参照和选件约束。
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum BomExportKind {
    Location,
    /// 从查看器转换的局部装配图，必须携带同一图单的 source。
    Viewer,
    Assembly,
    Pair,
    Prefab,
    Part,
    Exploded,
    Foolproof,
}

/// 一张图的选件、参照和取景参数。可选参数省略时由引擎取默认值。
/// context 通过完整的 STEP 实例路径指定白模参照。
/// 局部图省略 style 时使用强调色，定位图不接受 style。
/// 视图册有多张图时，selectionSha256 逐张核对顺序、标题、选件和参照。
#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct BomExportView {
    pub kind: BomExportKind,
    pub title: String,
    pub focus: Vec<BomExportFocus>,
    #[serde(default)]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub context: Vec<String>,
    #[serde(default, deserialize_with = "present")]
    pub style: Option<RenderStyle>,
    #[serde(default, deserialize_with = "present")]
    pub selection_sha256: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub direction: Option<ViewDirection>,
    #[serde(default, deserialize_with = "present")]
    pub view_direction: Option<[f64; 3]>,
    #[serde(default, deserialize_with = "present")]
    pub side: Option<Side>,
    #[serde(default, deserialize_with = "present")]
    pub framing: Option<Framing>,
    #[serde(default, deserialize_with = "section")]
    pub section: Option<SectionPlane>,
    #[serde(default, deserialize_with = "explode")]
    pub explode: Option<Explode>,
    #[serde(default, deserialize_with = "present")]
    pub size: Option<CadImageSize>,
}

/// 出图选中的生产 BOM 行和该行的安装位置。
/// 省略 occurrences 表示选该行全部已认定的实例，不能传空数组或 null。
#[derive(Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct BomExportFocus {
    pub row: u32,
    #[serde(default, deserialize_with = "present")]
    pub occurrences: Option<Vec<String>>,
}

/// 目标图像的宽和高，单位为像素。
#[derive(Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct CadImageSize {
    pub width: u32,
    pub height: u32,
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

// 持久化配方允许额外字段，出图计划不能把拼错的参数当成自动取值。
fn explode<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Explode>, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input {
        #[serde(default, deserialize_with = "present")]
        direction: Option<[f64; 3]>,
        #[serde(default, deserialize_with = "present")]
        distance: Option<f64>,
    }
    let Input {
        direction,
        distance,
    } = Input::deserialize(d)?;
    Ok(Some(Explode {
        direction,
        distance,
    }))
}

fn section<'de, D: Deserializer<'de>>(d: D) -> Result<Option<SectionPlane>, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input {
        origin: [f64; 3],
        normal: [f64; 3],
    }
    let Input { origin, normal } = Input::deserialize(d)?;
    Ok(Some(SectionPlane { origin, normal }))
}
