//! SolidCraft 升版实测探针。一次跑完：CLI 读实例树、MCP 打开、拾取、与应用相同的出图和候选命令，
//! 结果和 summary.md 写进 Git 仓库外的 `--out` 目录。summary.md 和 probe.json 只写结论、错误类别和
//! 实例 ID，报错原文另存 raw-errors.json。
//!
//! cargo run -p sop-render --example solidcraft_probe -- --solidcraft <exe> --step <file.step>
//!     --out <目录> --baseline <上一版 CLI 读出的实例树 JSON> [--focus 2/6]

use std::collections::{BTreeMap, VecDeque};
use std::error::Error;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sop_ingest::{Occurrence, SolidCraft, SolidCraftStep, file_sha256, read_occurrences};
use sop_model::{Callout, Rect, Side, ViewPurpose, ViewSource};
use sop_render::{FocusTarget, RenderError, RenderedView, Renderer, ViewRequest};

type Res<T> = Result<T, Box<dyn Error>>;

const STEP_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const EXPORT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// 与冒烟测试相同的面板，出图 1512×1134。
const PANEL: Rect = Rect {
    x: 1_000_000,
    y: 1_000_000,
    cx: 7_200_000,
    cy: 5_400_000,
};
/// 自动挑上下文件：最多查看的同级实例数，取其中离焦点件最近的几个。
const SIBLINGS_SCANNED: usize = 30;
const CONTEXT_PARTS: usize = 2;
/// 竖直射线的落点：包围盒中心，加八个方向两圈。
const RINGS: [f64; 2] = [0.35, 0.7];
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
const MOVE_MM: f64 = 50.0;
/// 找带圆柱面的实体：近处没有时，最多再查实例树里这么多个实例；取前几个圆柱做点分类。
const GEOMETRY_SCANNED: usize = 20;
const CLASSIFIED_CYLINDERS: usize = 3;

/// docs/verification/solidcraft.md 里 0.53.0 的整机记录。
const REF_CLI: &str = "280–306 s（只解析加网格）；989 s（加载并 eval）";
const REF_OPEN: &str = "1,416–2,134 s";
const REF_FIT: &str = "20.2 s";
const REF_PICK_FIRST: &str = "28.0 s";
const REF_PICK_LATER: &str = "1.8–3.3 s";
const REF_OVERVIEW: &str = "11.8 s（只算截图）";

fn main() -> Res<()> {
    let args = Args::parse()?;
    let out = std::path::absolute(&args.out)?;
    if let Some(repo) = git_ancestor(&out)? {
        return Err(format!(
            "--out 不能放在 Git 仓库或工作树里（{}）：结果里有真实零件名",
            repo.display()
        )
        .into());
    }
    fs::create_dir_all(&out)?;
    let mut probe = Probe::new(out);
    let result = run(&args, &mut probe);
    if let Err(e) = &result {
        let reason = probe.error("中止", error_kind(e.as_ref()), e.to_string());
        probe.fact("中止", reason);
    }
    probe.save()?;
    println!("{}", probe.out.join("summary.md").display());
    result
}

struct Args {
    exe: PathBuf,
    step: PathBuf,
    out: PathBuf,
    focus: Option<String>,
    baseline: PathBuf,
}

impl Args {
    fn parse() -> Res<Self> {
        let mut given = BTreeMap::new();
        let mut items = std::env::args().skip(1);
        while let Some(key) = items.next() {
            if !["--solidcraft", "--step", "--out", "--focus", "--baseline"].contains(&key.as_str())
            {
                return Err(format!("不认识的参数 {key}").into());
            }
            let value = items.next().ok_or_else(|| format!("{key} 缺少取值"))?;
            given.insert(key, value);
        }
        let path = |key: &str| {
            given
                .get(key)
                .map(PathBuf::from)
                .ok_or_else(|| format!("缺少 {key}"))
        };
        Ok(Self {
            exe: path("--solidcraft")?,
            step: path("--step")?,
            out: path("--out")?,
            focus: given.get("--focus").cloned(),
            baseline: path("--baseline")?,
        })
    }
}

/// 一个装配实例：路径、包围盒和世界坐标下的实体名，以及属性里量不出的实体数和警告数。
#[derive(Clone)]
struct Part {
    path: Vec<u64>,
    bounds: Bounds,
    bodies: Vec<String>,
    unmeasured: usize,
    warnings: usize,
}

fn run(args: &Args, probe: &mut Probe) -> Res<()> {
    // 先读基线，读不了就不必花几十分钟冷读整机。
    let baseline = read_occurrences(&fs::read(&args.baseline)?)?;
    let size = fs::metadata(&args.step)?.len();
    let sha = file_sha256(&args.step)?;
    probe.fact(
        "STEP",
        format!(
            "{:.1} MB，SHA-256 {}",
            size as f64 / 1e6,
            sha.get(..12).unwrap_or(&sha)
        ),
    );

    // CLI：应用导入时读实例树的同一条路径，缓存放在新建的空目录里，保证是冷读。
    let cli = SolidCraft::new(&args.exe);
    let version = match cli.version() {
        Ok(version) => version,
        Err(e) => probe.error("CLI 版本", "CLI 调用失败", e.to_string()),
    };
    probe.fact("CLI 版本", version);
    let mut occurrences = Vec::new();
    {
        let cache = tempfile::Builder::new()
            .prefix("cli-cache-")
            .tempdir_in(&probe.out)?;
        let label = "CLI run component.list（含 STEP 摘要）";
        let started = Instant::now();
        match cli.assembly(&args.step, cache.path()) {
            Ok(bytes) => {
                probe.timing(label, REF_CLI, Ok(secs(started)), "");
                fs::write(probe.out.join("cli-component-list.json"), &bytes)?;
                match read_occurrences(&bytes) {
                    Ok(list) => occurrences = list,
                    Err(e) => {
                        let reason = probe.error("CLI 实例树可读", "实例树无法解析", e.to_string());
                        probe.check("CLI 实例树可读", Some(false), reason);
                    }
                }
            }
            Err(e) => {
                let reason = probe.error(label, "CLI 调用失败", e.to_string());
                probe.timing(label, REF_CLI, Err(reason), "");
            }
        }
    }
    let (same, detail) = compare(&baseline, &occurrences);
    probe.check(
        "实例树与 --baseline 一致（实例 ID、名称路径、组件名）",
        Some(same),
        detail,
    );
    probe.save()?;

    let prepared = SolidCraftStep::prepare(&args.step)?;
    let started = Instant::now();
    let mut renderer = match Renderer::open(&args.exe, prepared.as_path(), &probe.out) {
        Ok(renderer) => renderer,
        Err(e) => {
            let reason = probe.error("MCP open", kind(&e), e.to_string());
            probe.timing("MCP open", REF_OPEN, Err(reason), "");
            return Err("MCP 打开模型失败".into());
        }
    };
    let r = &mut renderer;
    probe.timing(
        "MCP open",
        REF_OPEN,
        Ok(secs(started)),
        "含启动、握手和 version",
    );
    probe.fact("MCP 版本", r.version().to_owned());
    probe.save()?;

    match command(r, "component.list", json!({}), STEP_TIMEOUT) {
        Ok((value, seconds)) => {
            probe.timing("MCP component.list", "—", Ok(seconds), "");
            match read_occurrences(&serde_json::to_vec(&value)?) {
                Ok(list) if occurrences.is_empty() => {
                    occurrences = list;
                    probe.check(
                        "MCP 实例树与 CLI 一致",
                        None,
                        "CLI 没有给出实例树，改用 MCP 的".to_owned(),
                    );
                }
                Ok(list) => {
                    let (same, detail) = compare(&occurrences, &list);
                    probe.check("MCP 实例树与 CLI 一致", Some(same), detail);
                }
                Err(e) => {
                    let reason =
                        probe.error("MCP 实例树与 CLI 一致", "实例树无法解析", e.to_string());
                    probe.check("MCP 实例树与 CLI 一致", Some(false), reason);
                }
            }
        }
        Err(e) => {
            let reason = probe.error("MCP component.list", kind(&e), e.to_string());
            probe.timing("MCP component.list", "—", Err(reason), "");
        }
    }
    let depth = occurrences.iter().map(depth).max().unwrap_or(0);
    probe.fact("实例", format!("{} 个，最深 {depth} 层", occurrences.len()));

    let (focus_path, chosen) = match &args.focus {
        Some(text) => (parse_path(text)?, "指定"),
        None => (
            auto_focus(&occurrences).ok_or("实例树里没有带实体的实例，请用 --focus 指定")?,
            "自动选取",
        ),
    };
    let (focus, seconds) = part(r, &focus_path)?;
    probe.timing("occurrence.properties（焦点件）", "—", Ok(seconds), "");
    probe.fact(
        "焦点件",
        format!(
            "{}（{chosen}），{} 个实体；unmeasured_bodies {} 个，warnings {} 条",
            join(&focus.path),
            focus.bodies.len(),
            focus.unmeasured,
            focus.warnings
        ),
    );

    let mut scanned = Vec::new();
    let mut times = Vec::new();
    for sibling in siblings(&occurrences, &focus.path).take(SIBLINGS_SCANNED) {
        match part(r, &sibling) {
            Ok((part, seconds)) => {
                times.push(seconds);
                scanned.push((distance(part.bounds.center(), focus.bounds.center()), part));
            }
            Err(e) => {
                let label = format!("occurrence.properties {}", join(&sibling));
                let reason = probe.error(&label, error_kind(e.as_ref()), e.to_string());
                probe.check(label, Some(false), reason);
                break;
            }
        }
    }
    if !scanned.is_empty() {
        probe.fact(
            "同级实例的 occurrence.properties",
            format!(
                "{} 个实例；unmeasured_bodies 共 {} 个，warnings 共 {} 条",
                scanned.len(),
                scanned
                    .iter()
                    .map(|(_, part)| part.unmeasured)
                    .sum::<usize>(),
                scanned.iter().map(|(_, part)| part.warnings).sum::<usize>()
            ),
        );
    }
    scanned.sort_by(|a, b| a.0.total_cmp(&b.0));
    let context: Vec<Part> = scanned
        .into_iter()
        .take(CONTEXT_PARTS)
        .map(|(_, part)| part)
        .collect();
    if !times.is_empty() {
        times.sort_by(f64::total_cmp);
        let (low, mid, high) = (times[0], times[times.len() / 2], times[times.len() - 1]);
        probe.timing(
            format!("occurrence.properties ×{}（中位）", times.len()),
            "—",
            Ok(mid),
            &format!("最短 {low:.2} s，最长 {high:.2} s"),
        );
    }
    probe.fact(
        "上下文件",
        if context.is_empty() {
            "无".to_owned()
        } else {
            context
                .iter()
                .map(|part| join(&part.path))
                .collect::<Vec<_>>()
                .join("、")
        },
    );
    probe.save()?;

    let rays = vertical_rays(focus.bounds);
    for (n, label, reference) in [
        (1, "view.pick 第一次", REF_PICK_FIRST),
        (2, "view.pick 第二次", REF_PICK_LATER),
    ] {
        match command(
            r,
            "view.pick",
            json!({ "rays": rays, "all": true }),
            STEP_TIMEOUT,
        ) {
            Ok((value, seconds)) => {
                probe.timing(
                    label,
                    reference,
                    Ok(seconds),
                    &format!("{} 条射线", rays.len()),
                );
                probe.write(&format!("pick-{n}.json"), &value)?;
                if n == 1 {
                    probe.check(
                        "竖直射线拾取命中焦点件",
                        Some(find_hit(&value, &focus.path).is_some()),
                        String::new(),
                    );
                }
            }
            Err(e) => {
                let reason = probe.error(label, kind(&e), e.to_string());
                probe.timing(label, reference, Err(reason), "");
            }
        }
    }
    let label = "render.camera.fit 第一次";
    match command(
        r,
        "render.camera.fit",
        json!({ "aspect": 1512.0 / 1134.0 }),
        STEP_TIMEOUT,
    ) {
        Ok((value, seconds)) => {
            probe.timing(label, REF_FIT, Ok(seconds), "");
            probe.write("camera-fit.json", &value)?;
        }
        Err(e) => {
            let reason = probe.error(label, kind(&e), e.to_string());
            probe.timing(label, REF_FIT, Err(reason), "");
        }
    }
    probe.save()?;

    let context_paths: Vec<Vec<u64>> = context.iter().map(|part| part.path.clone()).collect();
    let mut front_camera = None;
    for (name, purpose, side, reference) in [
        ("local-front", ViewPurpose::LocalAssembly, Side::Front, "—"),
        ("local-back", ViewPurpose::LocalAssembly, Side::Back, "—"),
        (
            "overview-front",
            ViewPurpose::Overview,
            Side::Front,
            REF_OVERVIEW,
        ),
    ] {
        let shown = if purpose == ViewPurpose::Overview {
            &[][..]
        } else {
            &context_paths[..]
        };
        let request = view_request(name, purpose, side, &focus.path, shown);
        let started = Instant::now();
        match r.render(&request) {
            Ok(view) => {
                probe.timing(
                    format!("出图 {name}"),
                    reference,
                    Ok(secs(started)),
                    "Renderer::render 全程：查属性、显隐、着色、拾取、截图、恢复",
                );
                record_render(probe, name, &request, &view, &focus.path)?;
                if name == "local-front" {
                    front_camera = camera_json(&view);
                }
            }
            Err(e) => {
                let label = format!("出图 {name}");
                let reason = probe.error(&label, kind(&e), e.to_string());
                probe.timing(label, reference, Err(reason), "");
            }
        }
        probe.save()?;
    }
    probe.check("出图后会话未中断", Some(!r.is_broken()), String::new());

    if let Err(e) = repeated_check(r, probe, &occurrences, &focus) {
        let label = "重复实例拾取各自命中";
        let reason = probe.error(label, error_kind(e.as_ref()), e.to_string());
        probe.check(label, Some(false), reason);
    }
    if let Err(e) = nested_check(r, probe, &occurrences) {
        let label = "三层嵌套实例";
        let reason = probe.error(label, error_kind(e.as_ref()), e.to_string());
        probe.check(label, Some(false), reason);
    }
    if let Err(e) = geometry_facts(r, probe, &focus, &context, &occurrences) {
        let label = "几何事实";
        let reason = probe.error(label, error_kind(e.as_ref()), e.to_string());
        probe.check(label, Some(false), reason);
    }
    candidates(r, probe, &focus, &context, front_camera, &occurrences)
}

/// 判断凸凹要用的几何事实：找一个带圆柱面的实体（先焦点件，再上下文件，再按实例树往下找），
/// 跑 body_topology 的 all 和 cylinders，再在圆柱面上取点，连同沿径向往两侧各偏一点的点跑
/// inspect.classify_points。说明里只写实例路径，不写实体名。
fn geometry_facts(
    r: &mut Renderer,
    probe: &mut Probe,
    focus: &Part,
    context: &[Part],
    occurrences: &[Occurrence],
) -> Res<()> {
    let mut tried = Vec::new();
    let mut chosen = None;
    let mut queue: VecDeque<(Vec<u64>, String)> = std::iter::once(focus)
        .chain(context)
        .flat_map(|part| {
            part.bodies
                .iter()
                .map(|body| (part.path.clone(), body.clone()))
        })
        .collect();
    let mut later = occurrences
        .iter()
        .filter(|o| !o.bodies.is_empty())
        .take(GEOMETRY_SCANNED);
    while chosen.is_none() && !r.is_broken() {
        let Some((path, body)) = queue.pop_front() else {
            // 近处的实体都没有圆柱面，再从实例树里取下一个实例的实体。
            let Some(next) = later.next() else { break };
            let path = parse_path(&next.occurrence_id)?;
            if let Ok((part, _)) = part(r, &path) {
                queue.extend(part.bodies.into_iter().map(|body| (path.clone(), body)));
            }
            continue;
        };
        if tried.contains(&body) {
            continue;
        }
        tried.push(body.clone());
        let params = json!({ "body": body, "faces": "cylinders" });
        if let Ok((value, seconds)) = tool(r, "body_topology", params, STEP_TIMEOUT)
            && count(&value, "cylinders") > 0
        {
            chosen = Some((path, body, value, seconds));
        }
    }
    let Some((path, body, cylinders, seconds)) = chosen else {
        let note = format!("查了 {} 个实体，都没有圆柱面", tried.len());
        for label in [
            "body_topology（faces: cylinders）",
            "body_topology（faces: all）",
            "inspect.classify_points",
        ] {
            probe.candidate(label, "未跑", &note, "");
        }
        return probe.save();
    };
    probe.fact(
        "几何事实取的实体",
        format!(
            "实例 {} 的实体，前后查过 {} 个实体",
            join(&path),
            tried.len()
        ),
    );

    probe.write("geom-body-topology-cylinders.json", &cylinders)?;
    let merged = cylinders["cylinders"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let with = |key: &str| {
        merged
            .iter()
            .filter(|c| c.get(key).is_some_and(|v| !v.is_null()))
            .count()
    };
    probe.candidate(
        "body_topology（faces: cylinders）",
        "可用",
        &format!(
            "{seconds:.1} s；合并圆柱 {} 个，带 names {}，带 extent {}",
            merged.len(),
            with("names"),
            with("extent")
        ),
        "geom-body-topology-cylinders.json",
    );

    let all = attempt(
        r,
        probe,
        "body_topology（faces: all）",
        "geom-body-topology-all.json",
        |r| {
            tool(
                r,
                "body_topology",
                json!({ "body": body, "faces": "all" }),
                STEP_TIMEOUT,
            )
        },
        cylinder_face_fields,
    )?;
    let faces = all
        .as_ref()
        .and_then(|v| v["faces"].as_array().cloned())
        .unwrap_or_default();

    // 面级输出没有 point 或点落在轴线上的圆柱跳过，换下一个，凑够 CLASSIFIED_CYLINDERS 个样本为止。
    let mut samples = Vec::new();
    let mut skipped = 0;
    for cylinder in &merged {
        if samples.len() == CLASSIFIED_CYLINDERS {
            break;
        }
        let name = cylinder["names"][0].as_str();
        let face = faces
            .iter()
            .find(|f| name.is_some() && f["name"].as_str() == name);
        let (Some(origin), Some(axis), Some(radius), Some(point)) = (
            vec3(&cylinder["origin"]),
            vec3(&cylinder["axis"]),
            cylinder["radius"].as_f64(),
            face.and_then(|f| vec3(&f["point"])),
        ) else {
            skipped += 1;
            continue;
        };
        let offset: [f64; 3] = std::array::from_fn(|i| point[i] - origin[i]);
        let along = offset[0] * axis[0] + offset[1] * axis[1] + offset[2] * axis[2];
        let radial: [f64; 3] = std::array::from_fn(|i| offset[i] - along * axis[i]);
        let length = distance(radial, [0.0; 3]);
        if length <= 0.0 {
            skipped += 1;
            continue;
        }
        let radial = radial.map(|v| v / length);
        let step = (radius * 0.02).clamp(0.01, 0.2);
        let points = [
            point,
            std::array::from_fn::<f64, 3, _>(|i| point[i] + step * radial[i]),
            std::array::from_fn::<f64, 3, _>(|i| point[i] - step * radial[i]),
        ];
        let params = json!({ "body": body, "points": points, "face": name.map_or_else(|| json!(point), |n| json!(n)) });
        let started = Instant::now();
        let reply = command(r, "inspect.classify_points", params.clone(), STEP_TIMEOUT);
        let result = match reply {
            Ok((value, _)) => value,
            Err(e) => {
                json!({ "error": probe.error("inspect.classify_points", kind(&e), e.to_string()) })
            }
        };
        let classes: Vec<&str> = result["results"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| c["class"].as_str().unwrap_or("?"))
            .collect();
        let normal = vec3(&result["results"][0]["normal"]);
        // 法向指向材料外：孔的法向朝轴，凸面的背离轴。沿法向往外的点应在材料外，往里的在材料内。
        let facing = normal.map(|n| n[0] * radial[0] + n[1] * radial[1] + n[2] * radial[2]);
        let expected = facing.map(|f| {
            if f < 0.0 {
                ["on", "inside", "outside"]
            } else {
                ["on", "outside", "inside"]
            }
        });
        let agrees = expected.is_some_and(|e| classes == e);
        samples.push(json!({
            "cylinder": cylinder,
            "face": name,
            "step_mm": step,
            "radial": radial,
            "params": params,
            "seconds": secs(started),
            "result": result,
            "kind": facing.map(|f| if f < 0.0 { "法向朝轴（孔）" } else { "法向背离轴（凸面）" }),
            "consistent": agrees,
        }));
    }
    probe.write("geom-classify-points.json", &Value::Array(samples.clone()))?;
    let summary: Vec<String> = samples
        .iter()
        .map(|s| match s["kind"].as_str() {
            Some(kind) => format!(
                "R{:.2} {kind}，三点 {}",
                s["cylinder"]["radius"].as_f64().unwrap_or(f64::NAN),
                s["result"]["results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| c["class"].as_str().unwrap_or("?"))
                    .collect::<Vec<_>>()
                    .join("/")
            ),
            None => s["result"]["error"]
                .as_str()
                .unwrap_or("没有返回 results")
                .to_owned(),
        })
        .chain((skipped > 0).then(|| format!("跳过没有 point 或点在轴线上的圆柱 {skipped} 个")))
        .collect();
    let ran = samples.iter().any(|s| s["result"]["results"].is_array());
    probe.candidate(
        "inspect.classify_points",
        if ran {
            "可用"
        } else if samples.is_empty() {
            "未跑"
        } else {
            "不可用"
        },
        &summary.join("；"),
        "geom-classify-points.json",
    );
    // 至少一个有效样本才判定；有样本时每个都要和法向一致。
    let verdict = (!samples.is_empty()).then(|| samples.iter().all(|s| s["consistent"] == true));
    probe.check(
        "classify_points：至少一个圆柱面样本，面上的点为 on 且带外法向，径向两侧一内一外并与法向一致",
        verdict,
        format!(
            "有效样本 {} 个，跳过 {skipped} 个（面级输出没有 point 或点在轴线上）",
            samples.len()
        ),
    );
    probe.save()
}

/// 面级输出里圆柱面的字段：有没有 point、有没有逐点法向。
fn cylinder_face_fields(value: &Value) -> String {
    let cylinders: Vec<&Value> = value["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["surface_type"] == "cylinder")
        .collect();
    let has = |key: &str| {
        cylinders
            .iter()
            .filter(|f| f.get(key).is_some_and(|v| !v.is_null()))
            .count()
    };
    let mut keys: Vec<&str> = cylinders
        .iter()
        .flat_map(|f| {
            f.as_object()
                .into_iter()
                .flat_map(|o| o.keys().map(String::as_str))
        })
        .collect();
    keys.sort_unstable();
    keys.dedup();
    format!(
        "圆柱面 {} 个：带 point {}，带 normal {}，plane_normal 非空 {}；字段 {}",
        cylinders.len(),
        has("point"),
        has("normal"),
        has("plane_normal"),
        keys.join(",")
    )
}

/// 同一零件的两个实例：竖直射线要分别命中各自的实例路径。
fn repeated_check(
    r: &mut Renderer,
    probe: &mut Probe,
    occurrences: &[Occurrence],
    focus: &Part,
) -> Res<()> {
    let label = "重复实例拾取各自命中";
    let mut groups: BTreeMap<&str, Vec<&Occurrence>> = BTreeMap::new();
    for o in occurrences.iter().filter(|o| !o.bodies.is_empty()) {
        groups.entry(&o.component_name).or_default().push(o);
    }
    let focus_id = join(&focus.path);
    let pair = groups
        .values()
        .find(|list| list.len() > 1 && list.iter().any(|o| o.occurrence_id == focus_id))
        .or_else(|| groups.values().find(|list| list.len() > 1));
    let Some(pair) = pair else {
        probe.check(label, None, "模型里没有重复实例".to_owned());
        return Ok(());
    };
    let mut found = Vec::new();
    let mut record = Vec::new();
    for o in pair.iter().take(2) {
        let path = parse_path(&o.occurrence_id)?;
        let (part, _) = part(r, &path)?;
        let (pick, _) = command(
            r,
            "view.pick",
            json!({ "rays": vertical_rays(part.bounds), "all": true }),
            STEP_TIMEOUT,
        )?;
        let hit = find_hit(&pick, &path);
        record.push(json!({ "path": o.occurrence_id, "hit": hit }));
        found.push((o.occurrence_id.clone(), hit));
    }
    probe.write("repeated.json", &Value::Array(record))?;
    let distinct = match (&found[0].1, &found[1].1) {
        (Some(a), Some(b)) => {
            a.get("occurrence") != b.get("occurrence") && a.get("body") != b.get("body")
        }
        _ => false,
    };
    probe.check(
        label,
        Some(distinct),
        format!(
            "{} 与 {}：命中的实例路径和实体名{}",
            found[0].0,
            found[1].0,
            if distinct {
                "各不相同"
            } else {
                "缺失或相同"
            }
        ),
    );
    probe.save()
}

/// 三层以上的嵌套实例：拾取返回完整路径，并以它为焦点出一张局部图。
fn nested_check(r: &mut Renderer, probe: &mut Probe, occurrences: &[Occurrence]) -> Res<()> {
    let Some(nested) = occurrences
        .iter()
        .find(|o| depth(o) >= 3 && !o.bodies.is_empty())
    else {
        probe.check(
            "三层嵌套实例",
            None,
            "模型里没有三层以上带实体的实例".to_owned(),
        );
        return Ok(());
    };
    let path = parse_path(&nested.occurrence_id)?;
    let (part, _) = part(r, &path)?;
    let (pick, _) = command(
        r,
        "view.pick",
        json!({ "rays": vertical_rays(part.bounds), "all": true }),
        STEP_TIMEOUT,
    )?;
    let hit = find_hit(&pick, &path);
    probe.write(
        "nested-pick.json",
        &json!({ "path": nested.occurrence_id, "hit": hit }),
    )?;
    probe.check(
        "三层嵌套实例拾取返回完整路径",
        Some(hit.is_some()),
        nested.occurrence_id.clone(),
    );
    let request = view_request(
        "nested-front",
        ViewPurpose::LocalAssembly,
        Side::Front,
        &path,
        &[],
    );
    let started = Instant::now();
    match r.render(&request) {
        Ok(view) => {
            probe.timing(
                "出图 nested-front",
                "—",
                Ok(secs(started)),
                "以嵌套实例为焦点",
            );
            record_render(probe, "nested-front", &request, &view, &path)?;
        }
        Err(e) => {
            let reason = probe.error("出图 nested-front", kind(&e), e.to_string());
            probe.timing("出图 nested-front", "—", Err(reason), "");
        }
    }
    probe.save()
}

fn candidates(
    r: &mut Renderer,
    probe: &mut Probe,
    focus: &Part,
    context: &[Part],
    camera: Option<Value>,
    occurrences: &[Occurrence],
) -> Res<()> {
    let context_bodies: Vec<String> = context
        .iter()
        .flat_map(|part| part.bodies.iter().cloned())
        .collect();

    let mut pair = json!({ "bodies": focus.bodies });
    if !context_bodies.is_empty() {
        pair["against"] = json!(context_bodies);
    }
    let mut interference = pair.clone();
    interference["budget_s"] = json!(60);
    attempt(
        r,
        probe,
        "inspect.interference",
        "cand-interference.json",
        |r| command(r, "inspect.interference", interference, STEP_TIMEOUT),
        |v| {
            format!(
                "干涉 {}，检查 {} 个实体，候选对 {}，超时 {}",
                v["count"], v["checked"], v["pairs_candidate"], v["budget_exceeded"]
            )
        },
    )?;
    let mut clearance = pair;
    clearance["clearance"] = json!(5.0);
    clearance["nearest"] = json!(3);
    attempt(
        r,
        probe,
        "inspect.clearance",
        "cand-clearance.json",
        |r| command(r, "inspect.clearance", clearance, STEP_TIMEOUT),
        |v| {
            format!(
                "重叠 {}，5 mm 内 {}，检查 {} 对",
                count(v, "overlaps"),
                count(v, "near"),
                v["pairs_checked"]
            )
        },
    )?;

    // 视图 DXF 和剖切只看显示的实体：先隔离焦点件和上下文件，做完撤回。
    let shown: Vec<Vec<u64>> = std::iter::once(focus.path.clone())
        .chain(context.iter().map(|part| part.path.clone()))
        .collect();
    let isolated = command(
        r,
        "browser.visibility",
        json!({ "visible": true, "isolate": true, "paths": shown }),
        STEP_TIMEOUT,
    );
    if let Err(e) = isolated {
        let reason = format!(
            "隔离失败：{}",
            probe.error("隔离焦点件和上下文件", kind(&e), e.to_string())
        );
        probe.candidate("file.export_view_dxf", "未跑", &reason, "");
        probe.candidate("inspect.section", "未跑", &reason, "");
    } else {
        let view = camera.clone().map_or_else(
            || json!({ "view": "iso" }),
            |camera| json!({ "camera": camera }),
        );
        match &camera {
            Some(camera) => {
                let dxf = probe.out.join("local-front.dxf");
                let _ = fs::remove_file(&dxf);
                let params = json!({
                    "camera": camera,
                    "hidden": "omit",
                    "curves": "arcs",
                    "path": dxf.to_string_lossy(),
                });
                attempt(
                    r,
                    probe,
                    "file.export_view_dxf",
                    "cand-view-dxf.json",
                    |r| command(r, "file.export_view_dxf", params, STEP_TIMEOUT),
                    |v| {
                        let bytes = fs::metadata(&dxf).map(|m| m.len()).unwrap_or(0);
                        format!("local-front.dxf {bytes} B；stats {}", outline(&v["stats"]))
                    },
                )?;
            }
            None => probe.candidate("file.export_view_dxf", "未跑", "没有局部图相机", ""),
        }
        let x = focus.bounds.center()[0];
        let section = attempt(
            r,
            probe,
            "inspect.section",
            "cand-section.json",
            |r| {
                command(
                    r,
                    "inspect.section",
                    json!({ "plane": "YZ", "at": x }),
                    STEP_TIMEOUT,
                )
            },
            outline,
        )?;
        if section.is_some() {
            let mut shot = view;
            shot["width"] = json!(1512);
            shot["height"] = json!(1134);
            shot["grid"] = json!(false);
            shot["axes"] = json!(false);
            shot["path"] = json!(probe.out.join("section.png").to_string_lossy());
            match tool(r, "screenshot", shot, STEP_TIMEOUT) {
                Ok((value, _)) => {
                    probe.fact("截图渲染器", value["renderer"].to_string());
                    probe.write("section-screenshot.json", &value)?;
                }
                Err(e) => {
                    let reason = probe.error("剖切截图", kind(&e), e.to_string());
                    probe.fact("剖切截图", format!("失败：{reason}"));
                }
            }
            if let Err(e) = command(r, "inspect.section", json!({ "clear": true }), STEP_TIMEOUT) {
                let reason = probe.error("清除剖切", kind(&e), e.to_string());
                probe.fact("清除剖切", format!("失败：{reason}"));
            }
        }
        if let Err(e) = command(
            r,
            "browser.visibility",
            json!({ "visible": true, "unisolate": true }),
            STEP_TIMEOUT,
        ) {
            let reason = probe.error("取消隔离", kind(&e), e.to_string());
            probe.fact("取消隔离", format!("失败：{reason}"));
        }
    }
    probe.save()?;

    move_and_restore(r, probe, focus)?;

    let glb = probe.out.join("model.glb");
    // 同一输出目录重跑时，不拿上一次的文件当这次的结果。
    let _ = fs::remove_file(&glb);
    attempt(
        r,
        probe,
        "file.export（format: glb）",
        "cand-export-glb.json",
        |r| {
            command(
                r,
                "file.export",
                json!({ "path": glb.to_string_lossy(), "format": "glb" }),
                EXPORT_TIMEOUT,
            )
        },
        outline,
    )?;
    if glb.exists() {
        let summary = glb_summary(&glb_json(&glb)?, occurrences);
        probe.write("glb-nodes.json", &summary)?;
        probe.check(
            "GLB 节点按实例名逐层保留装配路径",
            Some(summary["placed_paths_missing"] == 0 && summary["duplicate_name_paths"] == 0),
            format!(
                "实例节点 {}，实体节点 {}；带实体的实例 {} 个，名称路径找不到的 {}，重名路径 {}，节点带 extras：{}",
                summary["occurrence_nodes"],
                summary["body_nodes"],
                summary["placed_occurrences"],
                summary["placed_paths_missing"],
                summary["duplicate_name_paths"],
                summary["has_extras"],
            ),
        );
    }
    probe.save()
}

/// 单独移动焦点件再复原。导入的装配由一个刚性组整体固定，内层实例直接移动会被拒，所以在检查点之后
/// 先解锁刚性组再移动；还原检查点一并撤回解锁和移动，最后核对刚性组和焦点件位置都回到原样。
fn move_and_restore(r: &mut Renderer, probe: &mut Probe, focus: &Part) -> Res<()> {
    let checkpoint = attempt(
        r,
        probe,
        "edit.checkpoint",
        "cand-checkpoint.json",
        |r| command(r, "edit.checkpoint", json!({}), STEP_TIMEOUT),
        outline,
    )?;
    let Some(id) = checkpoint.and_then(|v| v["checkpoint"].as_u64()) else {
        return probe.save();
    };
    let groups = |r: &mut Renderer| {
        command(
            r,
            "joint.list",
            json!({ "exclude_rigid_groups": true }),
            STEP_TIMEOUT,
        )
        .map(|(value, seconds)| (value["rigid_groups"].clone(), seconds))
    };
    let locked = attempt(
        r,
        probe,
        "joint.list",
        "cand-joint-list.json",
        groups,
        |v| format!("刚性组 {} 个", v.as_array().map_or(0, Vec::len)),
    )?;
    let components: Vec<Value> = locked
        .iter()
        .filter_map(Value::as_array)
        .flatten()
        .map(|group| group["component"].clone())
        .collect();
    if locked.is_none() {
        probe.candidate("component.unlock", "未跑", "joint.list 失败", "");
    } else if components.is_empty() {
        probe.candidate("component.unlock", "未跑", "没有刚性组", "");
    } else {
        attempt(
            r,
            probe,
            "component.unlock",
            "cand-component-unlock.json",
            |r| {
                let started = Instant::now();
                let mut replies = Vec::new();
                for component in &components {
                    let params = json!({ "component": component });
                    replies.push(command(r, "component.unlock", params, STEP_TIMEOUT)?.0);
                }
                Ok((Value::Array(replies), secs(started)))
            },
            |v| {
                let replies = v.as_array().map_or(&[][..], Vec::as_slice);
                let removed = replies
                    .iter()
                    .filter(|reply| reply["rigid_group"].is_u64())
                    .count();
                format!("解锁 {} 个组件，去掉刚性组 {removed} 个", replies.len())
            },
        )?;
    }

    let z = |r: &mut Renderer, probe: &mut Probe, label: &str| match part(r, &focus.path) {
        Ok((part, _)) => Some(part.bounds.center()[2] - focus.bounds.center()[2]),
        Err(e) => {
            probe.error(label, error_kind(e.as_ref()), e.to_string());
            None
        }
    };
    let last = focus.path.last().copied().unwrap_or_default();
    attempt(
        r,
        probe,
        "occurrence.move",
        "cand-occurrence-move.json",
        |r| {
            command(
                r,
                "occurrence.move",
                json!({
                    "occurrence": last,
                    "path": focus.path,
                    "space": "world",
                    "translate": [0.0, 0.0, MOVE_MM],
                    "move_grounded": true,
                }),
                STEP_TIMEOUT,
            )
        },
        outline,
    )?;
    let moved = z(r, probe, "移动后查焦点件属性");
    attempt(
        r,
        probe,
        "edit.restore_checkpoint",
        "cand-restore-checkpoint.json",
        |r| {
            command(
                r,
                "edit.restore_checkpoint",
                json!({ "checkpoint": id }),
                STEP_TIMEOUT,
            )
        },
        outline,
    )?;
    let restored = z(r, probe, "复原后查焦点件属性");
    let delta =
        |dz: Option<f64>| dz.map_or_else(|| "未取到".to_owned(), |dz| format!("{dz:.3} mm"));
    probe.check(
        format!("解锁刚性组后 occurrence.move 上移 {MOVE_MM} mm，edit.restore_checkpoint 复原位置"),
        Some(matches!((moved, restored), (Some(m), Some(b)) if (m - MOVE_MM).abs() < 1e-3 && b.abs() < 1e-3)),
        format!("移动后 Δz {}，复原后 Δz {}", delta(moved), delta(restored)),
    );

    let label = "还原检查点后刚性组与解锁前相同";
    match (&locked, groups(r)) {
        (Some(before), Ok((after, _))) => {
            let count = |v: &Value| v.as_array().map_or(0, Vec::len);
            probe.check(
                label,
                Some(*before == after),
                format!("解锁前 {} 个，复原后 {} 个", count(before), count(&after)),
            );
        }
        (None, _) => probe.check(label, None, "解锁前没有读到刚性组".to_owned()),
        (Some(_), Err(e)) => {
            let reason = probe.error(label, kind(&e), e.to_string());
            probe.check(label, Some(false), reason);
        }
    }
    probe.save()
}

/// 跑一个候选命令并记录；会话已中断时不再调用。说明里只写返回值的轮廓，原文写进 `file`。
fn attempt(
    r: &mut Renderer,
    probe: &mut Probe,
    label: &str,
    file: &str,
    call: impl FnOnce(&mut Renderer) -> Result<(Value, f64), RenderError>,
    summarize: impl FnOnce(&Value) -> String,
) -> Res<Option<Value>> {
    if r.is_broken() {
        probe.candidate(label, "未跑", "会话已中断", "");
        return Ok(None);
    }
    let result = match call(r) {
        Ok((value, seconds)) => {
            probe.write(file, &value)?;
            probe.candidate(
                label,
                "可用",
                &format!("{seconds:.1} s；{}", summarize(&value)),
                file,
            );
            Some(value)
        }
        Err(e) => {
            let reason = probe.error(label, kind(&e), e.to_string());
            probe.candidate(label, "不可用", &reason, "");
            None
        }
    };
    probe.save()?;
    Ok(result)
}

fn record_render(
    probe: &mut Probe,
    name: &str,
    request: &ViewRequest,
    view: &RenderedView,
    focus: &[u64],
) -> Res<()> {
    let png = format!("{name}.png");
    fs::write(probe.out.join(&png), &view.png)?;
    let size = png_size(&view.png).ok_or("出图不是 PNG")?;
    fs::write(
        probe.out.join(format!("{name}.svg")),
        overlay(&png, size, request.rect, &view.callouts),
    )?;
    probe.write(
        &format!("{name}.json"),
        &json!({ "view": view.view, "callouts": view.callouts, "findings": view.findings }),
    )?;
    let on_focus = view.view.anchors.iter().all(|anchor| {
        anchor
            .occurrence_path
            .as_deref()
            .and_then(|path| parse_path(path).ok())
            .is_some_and(|path| path.starts_with(focus))
    });
    let anchored = view.view.anchors.len();
    probe.check(
        format!("{name}：锚点落在焦点件上"),
        Some(anchored > 0 && on_focus),
        format!(
            "{anchored}/{} 个标注带锚点，待核项 {} 条；叠加图 {name}.svg",
            request.focus.len(),
            view.findings.len()
        ),
    );
    Ok(())
}

fn view_request(
    name: &str,
    purpose: ViewPurpose,
    side: Side,
    focus: &[u64],
    context: &[Vec<u64>],
) -> ViewRequest {
    ViewRequest {
        view_id: format!("Panel_{name}"),
        callout_prefix: format!("Callout_{name}_"),
        purpose,
        style: None,
        direction: None,
        focus: vec![FocusTarget {
            occurrence: join(focus),
            label: None,
        }],
        context: context.iter().map(|path| join(path)).collect(),
        hidden: Vec::new(),
        side,
        intent: "实测".to_owned(),
        rect: PANEL,
        explode: None,
        section: None,
        view_direction: None,
        framing: None,
    }
}

/// 在出图上画出标注框、引线和尖端：绿色尖端是拾取确认过的锚点，红色是退回包围盒中心的。
fn overlay(png: &str, [width, height]: [u32; 2], panel: Rect, callouts: &[Callout]) -> String {
    let px = |value: i32, start: i32, length: i32, pixels: u32| {
        f64::from(value - start) / f64::from(length) * f64::from(pixels)
    };
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}"><image href="{png}" width="{width}" height="{height}"/>"#
    );
    for callout in callouts {
        let tip = (
            px(callout.tip.x, panel.x, panel.cx, width),
            px(callout.tip.y, panel.y, panel.cy, height),
        );
        let (x, y) = (
            px(callout.rect.x, panel.x, panel.cx, width),
            px(callout.rect.y, panel.y, panel.cy, height),
        );
        let (w, h) = (
            px(callout.rect.cx, 0, panel.cx, width),
            px(callout.rect.cy, 0, panel.cy, height),
        );
        let color = if callout.anchor_id.is_some() {
            "#16A34A"
        } else {
            "#DC2626"
        };
        let _ = write!(
            svg,
            r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" fill="none" stroke="{color}" stroke-width="2"/><line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{color}" stroke-width="2"/><circle cx="{:.1}" cy="{:.1}" r="7" fill="none" stroke="{color}" stroke-width="2"/><circle cx="{:.1}" cy="{:.1}" r="2" fill="{color}"/>"#,
            x + w / 2.0,
            y + h / 2.0,
            tip.0,
            tip.1,
            tip.0,
            tip.1,
            tip.0,
            tip.1,
        );
    }
    svg.push_str("</svg>\n");
    svg
}

/// 前一张局部图的相机，换成 `view.apply` 和 `file.export_view_dxf` 的写法。
fn camera_json(view: &RenderedView) -> Option<Value> {
    let ViewSource::Cad { recipe } = &view.view.source else {
        return None;
    };
    let (eye, target) = (recipe.camera.eye, recipe.camera.target);
    let line: [f64; 3] = std::array::from_fn(|i| target[i] - eye[i]);
    let length = distance(eye, target);
    if length <= 0.0 {
        return None;
    }
    let forward = line.map(|v| v / length);
    Some(json!({
        "target": target,
        "yaw": forward[0].atan2(forward[1]),
        "pitch": (-forward[2]).asin(),
        "distance": length,
        "fov": 0,
    }))
}

/// GLB 的节点树：实例节点的名称路径对得上几个实例树里带实体的实例。
fn glb_summary(gltf: &Value, occurrences: &[Occurrence]) -> Value {
    let empty = Vec::new();
    let nodes = gltf["nodes"].as_array().unwrap_or(&empty);
    let root = gltf["scenes"][0]["nodes"][0].as_u64().unwrap_or(0);
    let mut parent: Vec<Option<usize>> = vec![None; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        for child in node["children"].as_array().into_iter().flatten() {
            if let Some(slot) = child
                .as_u64()
                .and_then(|c| usize::try_from(c).ok())
                .and_then(|c| parent.get_mut(c))
            {
                *slot = Some(index);
            }
        }
    }
    let name_path = |mut index: usize| {
        let mut names = Vec::new();
        for _ in 0..nodes.len() {
            if u64::try_from(index).ok() == Some(root) {
                break;
            }
            names.push(nodes[index]["name"].as_str().unwrap_or_default().to_owned());
            match parent[index] {
                Some(up) => index = up,
                None => break,
            }
        }
        names.reverse();
        names
    };
    let mut paths: BTreeMap<Vec<String>, usize> = BTreeMap::new();
    let mut body_nodes = 0;
    for (index, node) in nodes.iter().enumerate() {
        if node.get("mesh").is_some() {
            body_nodes += 1;
        } else if u64::try_from(index).ok() != Some(root) {
            *paths.entry(name_path(index)).or_default() += 1;
        }
    }
    let placed: Vec<&Occurrence> = occurrences
        .iter()
        .filter(|o| !o.bodies.is_empty())
        .collect();
    let missing: Vec<&str> = placed
        .iter()
        .filter(|o| !paths.contains_key(&o.path))
        .map(|o| o.occurrence_id.as_str())
        .collect();
    json!({
        "nodes": nodes.len(),
        "occurrence_nodes": paths.values().sum::<usize>(),
        "body_nodes": body_nodes,
        "placed_occurrences": placed.len(),
        "placed_paths_missing": missing.len(),
        "missing_examples": missing.iter().take(10).collect::<Vec<_>>(),
        "duplicate_name_paths": paths.values().filter(|&&n| n > 1).count(),
        "has_extras": nodes.iter().any(|node| node.get("extras").is_some()),
        "sample_paths": paths.keys().take(20).collect::<Vec<_>>(),
    })
}

/// 只读 GLB 头和 JSON 块。
fn glb_json(path: &Path) -> Res<Value> {
    let mut file = File::open(path)?;
    let mut head = [0u8; 20];
    file.read_exact(&mut head)?;
    if &head[..4] != b"glTF" || &head[16..20] != b"JSON" {
        return Err("不是 GLB 文件".into());
    }
    let length = u32::from_le_bytes(<[u8; 4]>::try_from(&head[12..16])?);
    let mut chunk = vec![0u8; usize::try_from(length)?];
    file.read_exact(&mut chunk)?;
    Ok(serde_json::from_slice(&chunk)?)
}

fn png_size(png: &[u8]) -> Option<[u32; 2]> {
    let read = |at: usize| {
        Some(u32::from_be_bytes(
            <[u8; 4]>::try_from(png.get(at..at + 4)?).ok()?,
        ))
    };
    Some([read(16)?, read(20)?])
}

fn command(
    r: &mut Renderer,
    id: &str,
    params: Value,
    timeout: Duration,
) -> Result<(Value, f64), RenderError> {
    tool(
        r,
        "call_command",
        json!({ "id": id, "params": params }),
        timeout,
    )
}

fn tool(
    r: &mut Renderer,
    name: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<(Value, f64), RenderError> {
    let started = Instant::now();
    let value = r.tool(name, arguments, timeout)?;
    Ok((value, secs(started)))
}

/// 摘要里用的错误类别；原文可能带零件名、实体名或路径，只进 raw-errors.json。
fn kind(e: &RenderError) -> &'static str {
    match e {
        RenderError::Command { message, .. } if message.contains("unknown command") => {
            "命令不存在（unknown command）"
        }
        RenderError::Command { .. } => "命令报错",
        RenderError::Timeout { .. } => "超时",
        RenderError::Exited { .. } => "进程已退出",
        RenderError::Protocol(_) => "返回内容无法识别",
        RenderError::Screenshot(_) => "截图无效",
        RenderError::Spawn(_) => "无法启动",
        RenderError::Invalid(_) => "参数无效",
        RenderError::Image(_) => "图片处理失败",
        RenderError::Io(_) => "读写文件失败",
        RenderError::Restore(_) => "恢复显示失败",
        RenderError::Broken => "会话已中断",
    }
}

fn error_kind(e: &(dyn Error + 'static)) -> &'static str {
    e.downcast_ref::<RenderError>().map_or("其他错误", kind)
}

fn part(r: &mut Renderer, path: &[u64]) -> Res<(Part, f64)> {
    let last = path.last().copied().ok_or("实例路径为空")?;
    let (value, seconds) = command(
        r,
        "occurrence.properties",
        json!({ "occurrence": last, "path": path }),
        STEP_TIMEOUT,
    )?;
    let bounds = Bounds::from_properties(&value)
        .ok_or_else(|| format!("实例 {} 的属性里没有包围盒", join(path)))?;
    let bodies = value["bodies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|body| body["name"].as_str().map(str::to_owned))
        .collect();
    Ok((
        Part {
            path: path.to_vec(),
            bounds,
            bodies,
            unmeasured: count(&value, "unmeasured_bodies"),
            warnings: count(&value, "warnings"),
        },
        seconds,
    ))
}

#[derive(Clone, Copy)]
struct Bounds {
    min: [f64; 3],
    max: [f64; 3],
}

impl Bounds {
    fn from_properties(value: &Value) -> Option<Self> {
        let read = |b: &Value| {
            Some(Self {
                min: vec3(&b["min"])?,
                max: vec3(&b["max"])?,
            })
        };
        value["bodies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|body| read(&body["bbox"]))
            .reduce(|a, b| Self {
                min: std::array::from_fn(|i| a.min[i].min(b.min[i])),
                max: std::array::from_fn(|i| a.max[i].max(b.max[i])),
            })
            .or_else(|| read(&value["total"]["bbox"]))
    }

    fn center(&self) -> [f64; 3] {
        std::array::from_fn(|i| (self.min[i] + self.max[i]) / 2.0)
    }
}

fn vec3(value: &Value) -> Option<[f64; 3]> {
    match value.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

/// 自上而下穿过包围盒的射线：中心一条，加八个方向两圈。
fn vertical_rays(bounds: Bounds) -> Vec<Value> {
    let center = bounds.center();
    let half = [
        (bounds.max[0] - bounds.min[0]) / 2.0,
        (bounds.max[1] - bounds.min[1]) / 2.0,
    ];
    let top = bounds.max[2] + 10.0 * distance(bounds.min, bounds.max) + 10.0;
    let mut offsets = vec![[0.0, 0.0]];
    for ring in RINGS {
        offsets.extend(DIRECTIONS.map(|[dx, dy]| [dx * ring * half[0], dy * ring * half[1]]));
    }
    offsets
        .into_iter()
        .map(|[dx, dy]| {
            json!({ "origin": [center[0] + dx, center[1] + dy, top], "dir": [0.0, 0.0, -1.0] })
        })
        .collect()
}

/// 全部射线的全部命中里，第一个实例路径以 `prefix` 开头的。
fn find_hit(pick: &Value, prefix: &[u64]) -> Option<Value> {
    pick["hits"]
        .as_array()?
        .iter()
        .filter_map(Value::as_array)
        .flatten()
        .find(|hit| {
            let path: Vec<u64> = hit["occurrence"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .collect();
            path.starts_with(prefix)
        })
        .cloned()
}

fn auto_focus(occurrences: &[Occurrence]) -> Option<Vec<u64>> {
    let placed = || occurrences.iter().filter(|o| !o.bodies.is_empty());
    let chosen = placed()
        .find(|o| depth(o) == 2)
        .or_else(|| placed().next())?;
    parse_path(&chosen.occurrence_id).ok()
}

/// 与焦点件同一父级、带实体的其他实例。
fn siblings<'a>(
    occurrences: &'a [Occurrence],
    focus: &'a [u64],
) -> impl Iterator<Item = Vec<u64>> + 'a {
    let parent = &focus[..focus.len().saturating_sub(1)];
    occurrences
        .iter()
        .filter(|o| !o.bodies.is_empty())
        .filter_map(|o| parse_path(&o.occurrence_id).ok())
        .filter(move |path| path.len() == focus.len() && path.starts_with(parent) && path != focus)
}

/// 两棵实例树逐个实例比较 ID、名称路径和组件名；说明里只写实例 ID。
fn compare(left: &[Occurrence], right: &[Occurrence]) -> (bool, String) {
    let index = |list: &[Occurrence]| {
        list.iter()
            .map(|o| {
                (
                    o.occurrence_id.clone(),
                    (o.path.clone(), o.component_name.clone()),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let (a, b) = (index(left), index(right));
    let only_a: Vec<&String> = a.keys().filter(|k| !b.contains_key(*k)).collect();
    let only_b: Vec<&String> = b.keys().filter(|k| !a.contains_key(*k)).collect();
    let changed: Vec<&String> = a
        .iter()
        .filter(|(k, v)| b.get(*k).is_some_and(|w| w != *v))
        .map(|(k, _)| k)
        .collect();
    let same = only_a.is_empty() && only_b.is_empty() && changed.is_empty();
    let examples: Vec<&String> = only_a
        .iter()
        .chain(&only_b)
        .chain(&changed)
        .take(5)
        .copied()
        .collect();
    (
        same,
        format!(
            "{} / {} 个实例；仅前者 {}，仅后者 {}，名称或组件不同 {}{}",
            a.len(),
            b.len(),
            only_a.len(),
            only_b.len(),
            changed.len(),
            if examples.is_empty() {
                String::new()
            } else {
                format!("，如 {examples:?}")
            }
        ),
    )
}

fn depth(o: &Occurrence) -> usize {
    o.occurrence_id.split('/').count()
}

fn parse_path(text: &str) -> Result<Vec<u64>, String> {
    text.trim()
        .split('/')
        .map(|step| step.trim().parse::<u64>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("实例路径无效：{text}"))
}

fn join(path: &[u64]) -> String {
    path.iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join("/")
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn count(value: &Value, key: &str) -> usize {
    value[key].as_array().map_or(0, Vec::len)
}

/// 返回值的轮廓：数值和布尔照写，数组只写项数，文本和对象只写有这一项，不带名称和路径。
fn outline(value: &Value) -> String {
    let field = |v: &Value| match v {
        Value::Array(items) => format!("{} 项", items.len()),
        Value::String(_) => "文本".to_owned(),
        Value::Object(_) => "{…}".to_owned(),
        other => other.to_string(),
    };
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(key, v)| format!("{key}={}", field(v)))
            .collect::<Vec<_>>()
            .join("，"),
        other => field(other),
    }
}

fn secs(started: Instant) -> f64 {
    started.elapsed().as_secs_f64()
}

/// `path` 或它的上级里第一个含 `.git` 的目录（仓库根或工作树）。除了字面路径，还把已存在的最深一级
/// 解析成真实路径再查，识别 junction、subst、8.3 短名和 `\\?\` 前缀。
fn git_ancestor(path: &Path) -> Res<Option<PathBuf>> {
    let existing = path
        .ancestors()
        .find(|p| p.exists())
        .ok_or("输出目录没有已存在的上级")?;
    let real = fs::canonicalize(existing)?;
    Ok([path, real.as_path()]
        .into_iter()
        .flat_map(Path::ancestors)
        .find(|p| p.join(".git").exists())
        .map(Path::to_path_buf))
}

/// 实测记录：每做完一段就重写 probe.json、summary.md 和 raw-errors.json，中途出错也留得下已测的部分。
struct Probe {
    out: PathBuf,
    facts: Vec<(String, String)>,
    timings: Vec<Value>,
    checks: Vec<Value>,
    candidates: Vec<Value>,
    raw: Vec<Value>,
}

impl Probe {
    fn new(out: PathBuf) -> Self {
        Self {
            out,
            facts: Vec::new(),
            timings: Vec::new(),
            checks: Vec::new(),
            candidates: Vec::new(),
            raw: Vec::new(),
        }
    }

    fn fact(&mut self, key: &str, value: String) {
        self.facts.push((key.to_owned(), value));
    }

    /// 报错原文记进 raw-errors.json，返回摘要里用的说法：错误类别和原文的序号。
    fn error(&mut self, label: &str, kind: &str, text: String) -> String {
        self.raw
            .push(json!({ "label": label, "kind": kind, "error": text }));
        format!("{kind}（原文见 raw-errors.json 第 {} 条）", self.raw.len())
    }

    fn timing(
        &mut self,
        label: impl Into<String>,
        reference: &str,
        result: Result<f64, String>,
        note: &str,
    ) {
        let (seconds, error) = match result {
            Ok(seconds) => (Some(seconds), None),
            Err(e) => (None, Some(e)),
        };
        self.timings.push(json!({
            "label": label.into(), "seconds": seconds, "error": error,
            "reference_0_53": reference, "note": note,
        }));
    }

    fn check(&mut self, label: impl Into<String>, passed: Option<bool>, detail: String) {
        self.checks
            .push(json!({ "label": label.into(), "passed": passed, "detail": detail }));
    }

    fn candidate(&mut self, label: &str, status: &str, detail: &str, file: &str) {
        self.candidates
            .push(json!({ "command": label, "status": status, "detail": detail, "file": file }));
    }

    fn write(&self, name: &str, value: &Value) -> Res<()> {
        fs::write(self.out.join(name), serde_json::to_vec_pretty(value)?)?;
        Ok(())
    }

    fn save(&self) -> Res<()> {
        self.write("raw-errors.json", &Value::Array(self.raw.clone()))?;
        let facts: serde_json::Map<String, Value> = self
            .facts
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        self.write(
            "probe.json",
            &json!({
                "facts": facts, "timings": self.timings,
                "checks": self.checks, "candidates": self.candidates,
            }),
        )?;

        let mut md = String::from("# SolidCraft 实测摘要\n\n");
        for (key, value) in &self.facts {
            writeln!(md, "- {key}：{}", cell(value))?;
        }
        md.push_str("\n## 耗时\n\n| 测量 | 本次 | 0.53.0 记录 | 说明 |\n|---|---|---|---|\n");
        for t in &self.timings {
            let now = match (t["seconds"].as_f64(), t["error"].as_str()) {
                (Some(seconds), _) => format!("{seconds:.1} s"),
                (_, Some(error)) => format!("失败：{}", cell(error)),
                _ => "—".to_owned(),
            };
            writeln!(
                md,
                "| {} | {now} | {} | {} |",
                text(&t["label"]),
                text(&t["reference_0_53"]),
                text(&t["note"])
            )?;
        }
        md.push_str("\n## 核对\n\n| 项目 | 结果 | 说明 |\n|---|---|---|\n");
        for c in &self.checks {
            let verdict = match c["passed"].as_bool() {
                Some(true) => "通过",
                Some(false) => "未通过",
                None => "未判定",
            };
            writeln!(
                md,
                "| {} | {verdict} | {} |",
                text(&c["label"]),
                text(&c["detail"])
            )?;
        }
        md.push_str("\n## 候选命令\n\n| 命令 | 结论 | 说明 | 输出 |\n|---|---|---|---|\n");
        for c in &self.candidates {
            writeln!(
                md,
                "| {} | {} | {} | {} |",
                text(&c["command"]),
                text(&c["status"]),
                text(&c["detail"]),
                text(&c["file"])
            )?;
        }
        fs::write(self.out.join("summary.md"), md)?;
        Ok(())
    }
}

fn text(value: &Value) -> String {
    cell(value.as_str().unwrap_or_default())
}

/// 表格单元格：不换行、不含竖线，过长截断。
fn cell(value: &str) -> String {
    let flat = value.replace(['\r', '\n'], " ").replace('|', "/");
    if flat.chars().count() > 300 {
        flat.chars().take(300).chain("…".chars()).collect()
    } else {
        flat
    }
}
