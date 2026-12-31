//! `sop bom`：查 BOM 各行在图纸里对不对得上，把对得上的行画出来。确认和否认只在界面上做。

use std::error::Error;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Subcommand, ValueEnum};
use serde::Deserialize;
use serde::de::{DeserializeSeed, Visitor};
use serde_json::{Value, json};
use sop_model::{BomExportPlan, BomLineReview, BomMatchState, ViewerSnapshot};
use sop_server::{
    BomFigures, MAX_FIGURE_ROWS, NearTarget, bom_difference_text, bom_plan_error, draw_bom_rows,
    export_bom_views, list_bom_neighbours, plan_bom_view, plan_bom_viewbook,
};

use crate::StoreArg;

#[derive(Subcommand)]
pub enum BomCommand {
    /// 列出 BOM 各行的判定，以及和图纸对不上的地方
    List {
        #[command(flatten)]
        store: StoreArg,
        /// 项目编号，见 `sop projects`
        project: String,
        /// 只列料号、图号、名称或规格里含有它的行
        #[arg(long)]
        find: Option<String>,
        /// 只列这种状态的行
        #[arg(long, value_enum)]
        state: Option<StateFilter>,
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
    /// 列出零件旁边是什么、属于哪行 BOM，用来给同款多件选同一安装位
    Near {
        #[command(flatten)]
        store: StoreArg,
        /// 项目编号，见 `sop projects`
        project: String,
        /// BOM 行号，逐件列出该行认定的全部实例；没对上的行只报差异
        #[arg(
            long,
            required_unless_present = "occurrences",
            conflicts_with = "occurrences"
        )]
        row: Option<u32>,
        /// 实例路径，用逗号分隔，见 `bom list --json` 的 occurrences
        #[arg(long, value_delimiter = ',')]
        occurrences: Vec<String>,
        /// SolidCraft 命令行程序；不给则用本程序旁边的那一个
        #[arg(long)]
        solidcraft: Option<PathBuf>,
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
    /// 核对桌面查看器快照或整本工位视图册，按顺序输出 JSON 图单
    Plan {
        #[command(flatten)]
        store: StoreArg,
        /// 项目编号，见 `sop projects`
        project: String,
        /// 桌面查看器保存的 JSON 快照
        #[arg(
            long,
            required_unless_present = "viewbook",
            conflicts_with = "viewbook"
        )]
        view: Option<PathBuf>,
        /// 完整工位视图册，含原件摘要和每张图的快照
        #[arg(long)]
        viewbook: Option<PathBuf>,
    },
    /// 按 BOM 行和指定实例批量出图，整批成功后写入新目录
    Export {
        #[command(flatten)]
        store: StoreArg,
        /// 项目编号，见 `sop projects`
        project: String,
        /// JSON 出图计划，包含 1 至 16 张图
        #[arg(long)]
        plan: PathBuf,
        /// 存放 PNG 和 manifest.json 的新目录，不能已存在
        #[arg(long)]
        out: PathBuf,
        /// SolidCraft 命令行程序；不给则用本程序旁边的那一个
        #[arg(long)]
        solidcraft: Option<PathBuf>,
        /// 输出与 manifest.json 相同的清单
        #[arg(long)]
        json: bool,
    },
    /// 画出指定行的整机定位图和局部放大图；有行没画出来时退出码为 1
    Render {
        #[command(flatten)]
        store: StoreArg,
        /// 项目编号，见 `sop projects`
        project: String,
        /// BOM 行号，用逗号分隔，一次最多 8 行；对不上的行只列差异
        #[arg(
            long,
            value_delimiter = ',',
            required_unless_present = "candidate",
            conflicts_with = "candidate"
        )]
        rows: Vec<u32>,
        /// 只看这一行待复核的候选长什么样
        #[arg(long)]
        candidate: Option<u32>,
        /// 作白模参照的实例路径，用逗号分隔；不给则用整机里最大的零件
        #[arg(long, value_delimiter = ',')]
        context: Vec<String>,
        /// 图片写到这个目录
        #[arg(long)]
        out: PathBuf,
        /// SolidCraft 命令行程序；不给则用本程序旁边的那一个
        #[arg(long)]
        solidcraft: Option<PathBuf>,
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum StateFilter {
    /// 对上，含工程师确认过的
    Matched,
    /// 待复核
    Review,
    /// 没找到
    Missing,
}

impl StateFilter {
    fn accepts(self, state: BomMatchState) -> bool {
        match self {
            Self::Matched => state.is_settled(),
            Self::Review => state == BomMatchState::NeedsReview,
            Self::Missing => state == BomMatchState::NotFound,
        }
    }
}

// Value 会用最后一个同名字段覆盖前值。按已解析的树核对原始键，避免两种显示状态被当作同一个。
struct UniqueKeys<'a>(&'a Value);

impl<'de> DeserializeSeed<'de> for UniqueKeys<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, input: D) -> Result<(), D::Error> {
        match self.0 {
            Value::Object(_) => input.deserialize_map(self),
            Value::Array(_) => input.deserialize_seq(self),
            _ => serde::de::IgnoredAny::deserialize(input).map(|_| ()),
        }
    }
}

impl<'de> Visitor<'de> for UniqueKeys<'_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("没有重复字段的视图册")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut seen = std::collections::HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            let value = &self.0[&key];
            if seen.contains(&key) {
                return Err(serde::de::Error::custom(format!("字段 {key} 重复")));
            }
            seen.insert(key);
            map.next_value_seed(UniqueKeys(value))?;
        }
        Ok(())
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let mut i = 0;
        loop {
            let item = &self.0[i];
            match seq.next_element_seed(UniqueKeys(item)) {
                Ok(Some(())) => i += 1,
                Ok(None) => return Ok(()),
                Err(e) if item.get("snapshot").is_some() => {
                    let name = item["name"].as_str().unwrap_or("未命名");
                    return Err(serde::de::Error::custom(format!(
                        "第 {} 项「{name}」：{e}",
                        i + 1
                    )));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

fn read_viewbook(bytes: &[u8]) -> Result<Value, serde_json::Error> {
    let value = serde_json::from_slice(bytes)?;
    UniqueKeys(&value).deserialize(&mut serde_json::Deserializer::from_slice(bytes))?;
    Ok(value)
}

pub fn run(command: BomCommand) -> Result<ExitCode, Box<dyn Error>> {
    match command {
        BomCommand::List {
            store,
            project,
            find,
            state,
            json,
        } => {
            let mut report = store.open_existing()?.bom_review_report(&project)?;
            let total = report.rows.len();
            report.rows.retain(|row| {
                state.is_none_or(|state| state.accepts(row.state))
                    && find.as_deref().is_none_or(|text| mentions(row, text))
            });
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(ExitCode::SUCCESS);
            }
            for row in &report.rows {
                print_row(row);
            }
            let count = |filter: StateFilter| {
                let accepted = report.rows.iter().filter(|row| filter.accepts(row.state));
                accepted.count()
            };
            println!(
                "共 {total} 行，列出 {} 行：对上 {}，待复核 {}，没找到 {}",
                report.rows.len(),
                count(StateFilter::Matched),
                count(StateFilter::Review),
                count(StateFilter::Missing)
            );
            Ok(ExitCode::SUCCESS)
        }
        BomCommand::Near {
            store,
            project,
            row,
            occurrences,
            solidcraft,
            json,
        } => {
            let store = store.open_existing()?;
            let exe = std::path::absolute(solidcraft.map_or_else(bundled_solidcraft, Ok)?)?;
            let target = row.map_or(NearTarget::Occurrences(occurrences), NearTarget::Row);
            let found = list_bom_neighbours(&store, &exe, &project, target, &|stage| {
                eprintln!("{stage}……");
            })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&found)?);
            } else {
                print_neighbours(&found);
            }
            Ok(ExitCode::SUCCESS)
        }
        BomCommand::Plan {
            store,
            project,
            view,
            viewbook,
        } => {
            let (path, kind) = match (&view, &viewbook) {
                (Some(path), None) => (path, "视图"),
                (None, Some(path)) => (path, "视图册"),
                _ => return Err("请用 --view 或 --viewbook 指定一份文件".into()),
            };
            let mut bytes = Vec::new();
            fs::File::open(path)
                .and_then(|file| {
                    file.take(ViewerSnapshot::MAX_BYTES + 1)
                        .read_to_end(&mut bytes)
                })
                .map_err(|e| format!("无法读取{kind} {}：{e}", path.display()))?;
            if bytes.len() as u64 > ViewerSnapshot::MAX_BYTES {
                return Err(format!("{kind}超过 16 MiB，请减少视图或选件").into());
            }
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            let invalid = |e| format!("{kind}格式无效：{e}");
            let store = store.open_existing()?;
            let plan = if viewbook.is_some() {
                plan_bom_viewbook(&store, &project, read_viewbook(bytes).map_err(invalid)?)?
            } else {
                let snapshot = serde_json::from_slice(bytes).map_err(invalid)?;
                plan_bom_view(&store, &project, &snapshot)?
            };
            println!("{}", serde_json::to_string_pretty(&plan)?);
            Ok(ExitCode::SUCCESS)
        }
        BomCommand::Export {
            store,
            project,
            plan,
            out,
            solidcraft,
            json,
        } => {
            let text = fs::read_to_string(&plan)
                .map_err(|e| format!("无法读取出图计划 {}：{e}", plan.display()))?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let plan: BomExportPlan = serde_json::from_str(text).map_err(|e| {
                let problem = serde_json::from_str::<Value>(text)
                    .map_or_else(|_| e.to_string(), |raw| bom_plan_error(&raw, &e));
                format!("出图计划 {}：{problem}", plan.display())
            })?;
            let store = store.open_existing()?;
            let exe = std::path::absolute(solidcraft.map_or_else(bundled_path, Ok)?)?;
            let manifest = export_bom_views(&store, &exe, &project, plan, &out, &|stage| {
                eprintln!("{stage}……");
            })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&manifest)?);
            } else {
                print_figures(&manifest);
                println!("清单：{}", out.join("manifest.json").display());
            }
            Ok(ExitCode::SUCCESS)
        }
        BomCommand::Render {
            store,
            project,
            rows,
            candidate,
            context,
            out,
            solidcraft,
            json,
        } => {
            if rows.len() > MAX_FIGURE_ROWS {
                return Err(format!("--rows 一次最多 {MAX_FIGURE_ROWS} 行").into());
            }
            let store = store.open_existing()?;
            let exe = std::path::absolute(solidcraft.map_or_else(bundled_solidcraft, Ok)?)?;
            let BomFigures {
                rows: judged,
                mut summary,
                figures,
            } = draw_bom_rows(&store, &exe, &project, rows, candidate, context, &|stage| {
                eprintln!("{stage}……");
            })?;
            save(&mut summary, &figures, &project, candidate.is_some(), &out)?;
            let drawn = summary["rows"].as_array().is_some_and(|rows| {
                rows.iter()
                    .all(|row| candidate.is_some() || !row["drawn"].is_null())
            });
            if json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                for row in &judged {
                    print_row(row);
                }
                print_figures(&summary);
                if !drawn {
                    println!(
                        "待复核和没找到的行没有出图，以前画过的图也不要再用。复核在「项目设置 → 资料」里做。"
                    );
                }
            }
            Ok(if drawn {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
    }
}

fn print_neighbours(found: &Value) {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let owners = |part: &Value| {
        let rows = list(&part["bomRows"]);
        if rows.is_empty() {
            return "没有 BOM 行".to_owned();
        }
        let named: Vec<String> = rows
            .iter()
            .map(|row| {
                let flag = match row["matchState"].as_str() {
                    Some("matched" | "confirmed") => "",
                    _ => "（待复核）",
                };
                format!("第{}行 {}{flag}", row["bomRow"], text(&row["name"]))
            })
            .collect();
        let more = match part["bomRowCount"].as_u64() {
            Some(count) if count > rows.len() as u64 => format!(" 等 {count} 行"),
            _ => String::new(),
        };
        named.join("、") + &more
    };
    let place = |part: &Value| {
        let at = |end: &str, i: usize| part["bounds"][end][i].as_f64().unwrap_or_default();
        let each = |f: &dyn Fn(usize) -> f64| [0, 1, 2].map(|i| format!("{:.1}", f(i)));
        format!(
            "中心 {}，尺寸 {}",
            each(&|i| (at("min", i) + at("max", i)) / 2.0).join(","),
            each(&|i| at("max", i) - at("min", i)).join("×")
        )
    };
    for target in list(&found["targets"]) {
        let from = target["bomRowsFrom"].as_str();
        println!(
            "{}  {}  {}{}  {}",
            text(&target["occurrence"]),
            text(&target["component"]),
            from.map(|path| format!("上级 {path}："))
                .unwrap_or_default(),
            owners(&target),
            place(&target)
        );
        for row in list(&target["bomRows"]) {
            if let Some(differences) = row["differences"].as_str() {
                println!("    第{}行差异：{differences}", row["bomRow"]);
            }
        }
        let items = list(&target["items"]);
        if items.is_empty() {
            println!("    1 mm 内没有别的零件");
        }
        for item in &items {
            println!(
                "    {}  {}  {}  {}",
                text(&item["occurrence"]),
                text(&item["component"]),
                owners(item),
                place(item)
            );
        }
        let total = target["total"].as_u64().unwrap_or_default();
        if total > items.len() as u64 {
            println!("    共 {total} 件，只列前 {} 件", items.len());
        }
    }
}

fn mentions(row: &BomLineReview, text: &str) -> bool {
    let text = text.trim().to_lowercase();
    [
        Some(&row.part_no),
        Some(&row.name),
        row.drawing_no.as_ref(),
        row.specification.as_ref(),
    ]
    .into_iter()
    .flatten()
    .any(|field| field.to_lowercase().contains(&text))
}

fn print_row(row: &BomLineReview) {
    let state = match row.state {
        BomMatchState::Matched => "对上",
        BomMatchState::Confirmed => "对上（工程师确认）",
        BomMatchState::NeedsReview => "待复核",
        BomMatchState::NotFound => "没找到",
    };
    let drawing = row.drawing_no.as_deref().unwrap_or(&row.part_no);
    println!("第{}行  {state}  {}  {drawing}", row.bom_row, row.name);
    if !row.differences.is_empty() {
        println!("    差异：{}", bom_difference_text(row));
    }
    for group in &row.candidates {
        println!(
            "    {}：{}，{} 件，{}",
            if row.state.is_settled() {
                "图纸"
            } else {
                "候选"
            },
            group.component,
            group.count,
            group.reason
        );
    }
    if row.expired {
        println!("    以前的裁定因图纸或 BOM 变化已失效");
    }
}

/// 写出图片，并把路径补进对应的 `views`。
fn save(
    summary: &mut Value,
    figures: &[(sop_model::StudioArtifact, Vec<u8>)],
    project: &str,
    candidate: bool,
    out: &Path,
) -> Result<(), Box<dyn Error>> {
    let views = summary["views"]
        .as_array_mut()
        .ok_or("出图结果缺少 views")?;
    if figures.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(out)?;
    for (n, (view, (artifact, png))) in views.iter_mut().zip(figures).enumerate() {
        let rows: Vec<String> = view["bomRows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Value::to_string)
            .collect();
        let kind = if view["role"] == "location" {
            "整机定位".to_owned()
        } else {
            format!("局部放大{n}")
        };
        let flag = if candidate { "候选待复核-" } else { "" };
        let path = out.join(format!("{flag}{project}-第{}行-{kind}.png", rows.join("-")));
        fs::write(&path, png)?;
        view["file"] = json!(path);
        view["title"] = json!(artifact.title);
    }
    Ok(())
}

fn print_figures(summary: &Value) {
    for row in summary["rows"].as_array().into_iter().flatten() {
        for owner in row["drawn"]["mergedInto"].as_array().into_iter().flatten() {
            println!(
                "第{}行有实例和第{owner}行是同一处，按第{owner}行的颜色画",
                row["bomRow"]
            );
        }
    }
    for view in summary["views"].as_array().into_iter().flatten() {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        println!("{}\n    {}", text(&view["file"]), text(&view["title"]));
        for warning in view["warnings"].as_array().into_iter().flatten() {
            println!("    注意：{}", text(warning));
        }
    }
    let omitted: Vec<String> = summary["detailOmittedRows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::to_string)
        .collect();
    if !omitted.is_empty() {
        println!("第 {} 行没有局部放大图", omitted.join("、"));
    }
}

fn bundled_path() -> Result<PathBuf, Box<dyn Error>> {
    Ok(std::env::current_exe()?
        .with_file_name(format!("solidcraft-cli{}", std::env::consts::EXE_SUFFIX)))
}

fn bundled_solidcraft() -> Result<PathBuf, Box<dyn Error>> {
    let exe = bundled_path()?;
    if exe.is_file() {
        Ok(exe)
    } else {
        Err("本程序旁边没有 solidcraft-cli，用 --solidcraft 指定它的位置".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewbook_does_not_override_repeated_fields() -> Result<(), Box<dyn Error>> {
        let file = r#"{"entries":[{},{"name":"工位视图","snapshot":{"display":{"explodeFactor":0.75,"\u0065xplodeFactor":0}}}]}"#;
        let problem = read_viewbook(file.as_bytes())
            .err()
            .ok_or("重复的拆解字段未被拒绝")?
            .to_string();
        assert!(
            problem.contains("第 2 项「工位视图」") && problem.contains("explodeFactor"),
            "{problem}"
        );
        assert!(read_viewbook(br#"{"version":2,"version":1}"#).is_err());
        let one = br#"{"entries":[{"name":"a","snapshot":{"ok":true}},{"name":"b","snapshot":{"ok":false}}]}"#;
        assert_eq!(read_viewbook(one)?, serde_json::from_slice::<Value>(one)?);
        Ok(())
    }
}
