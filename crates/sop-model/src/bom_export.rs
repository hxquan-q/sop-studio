//! `sop bom export` 的出图计划，不是项目或对话中的持久化数据。

use serde::{Deserialize, Deserializer, Serialize};

use crate::{Explode, Framing, SectionPlane, Side, ViewDirection};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BomExportPlan {
    pub views: Vec<BomExportView>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BomExportKind {
    Location,
    Assembly,
    Pair,
    Prefab,
    Part,
    Exploded,
    Foolproof,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BomExportView {
    pub kind: BomExportKind,
    pub title: String,
    pub focus: Vec<BomExportFocus>,
    /// 白模参照的完整 STEP 实例路径。
    #[serde(default)]
    pub context: Vec<String>,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BomExportFocus {
    pub row: u32,
    /// 仅省略时选该行全部已认定的实例，不能传空数组或 null。
    #[serde(default, deserialize_with = "present")]
    pub occurrences: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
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
