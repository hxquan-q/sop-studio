//! Pure safe business logic for `sop-authoring` (`isolate-step` & `align-jig`).
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuestError {
    InvalidInput { field: String, reason: String },
    CommandFailed { command: String, reason: String },
}

pub trait HostCommands {
    fn run_command(&mut self, command: &str, args_json: &str) -> Result<String, GuestError>;
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ActiveOccurrenceSpec {
    pub path: String,
    pub color: String,
    #[serde(default)]
    pub explode_vec_mm: [f64; 3],
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct IsolateStepParams {
    #[serde(default)]
    pub historical_occurrences: Vec<String>,
    #[serde(default)]
    pub active_occurrences: Vec<ActiveOccurrenceSpec>,
    #[serde(default)]
    pub hidden_occurrences: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AlignJigParams {
    pub jig_body: String,
    #[serde(default)]
    pub product_body: Option<String>,
    pub matrix: [[f64; 4]; 4],
    #[serde(default = "default_min_clearance")]
    pub min_clearance_mm: f64,
    #[serde(default = "default_max_gap")]
    pub max_gap_mm: f64,
}

fn default_min_clearance() -> f64 {
    -0.02
}

fn default_max_gap() -> f64 {
    0.5
}

fn is_valid_hex_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

pub fn dispatch_entry<H: HostCommands>(
    host: &mut H,
    entry: &str,
    params_json: &str,
) -> Result<String, GuestError> {
    match entry {
        "isolate-step" | "isolate_step" => run_isolate_step(host, params_json),
        "align-jig" | "align_jig" => run_align_jig(host, params_json),
        other => Err(GuestError::InvalidInput {
            field: "entry".to_string(),
            reason: format!("unknown entry `{other}`; expected `isolate-step` or `align-jig`"),
        }),
    }
}

fn run_isolate_step<H: HostCommands>(host: &mut H, params_json: &str) -> Result<String, GuestError> {
    let params: IsolateStepParams =
        serde_json::from_str(params_json).map_err(|e| GuestError::InvalidInput {
            field: "params".to_string(),
            reason: e.to_string(),
        })?;

    for item in &params.active_occurrences {
        if item.path.trim().is_empty() {
            return Err(GuestError::InvalidInput {
                field: "active_occurrences.path".to_string(),
                reason: "path must be non-empty".to_string(),
            });
        }
        if !is_valid_hex_color(&item.color) {
            return Err(GuestError::InvalidInput {
                field: "active_occurrences.color".to_string(),
                reason: format!("`{}` must be #RRGGBB hex", item.color),
            });
        }
        if !item.explode_vec_mm.iter().all(|v| v.is_finite() && v.abs() <= 1e5) {
            return Err(GuestError::InvalidInput {
                field: "active_occurrences.explode_vec_mm".to_string(),
                reason: "explode vector must be finite millimetres".to_string(),
            });
        }
    }

    if !params.historical_occurrences.is_empty() {
        // Ghosting is document state (`doc.appearances`), so it survives the run; show/hide is
        // view state, which the host keeps for the caller, so it is only reported back below.
        let ghost_args = json!({
            "bodies": params.historical_occurrences,
            "color": "#CBD5E1",
            "opacity": 0.28,
        });
        host.run_command("appearance.assign", &ghost_args.to_string())?;
    }

    let mut explode_moves = Vec::new();
    for active in &params.active_occurrences {
        let app_args = json!({
            "bodies": [active.path],
            "color": active.color,
            "opacity": 1.0,
        });
        host.run_command("appearance.assign", &app_args.to_string())?;

        let [dx, dy, dz] = active.explode_vec_mm;
        if dx * dx + dy * dy + dz * dz > 1e-9 {
            explode_moves.push(json!({
                "occurrence": active.path,
                "translate": [dx, dy, dz],
            }));
        }
    }

    let mut explode_skipped = None;
    if !explode_moves.is_empty() {
        if occurrence_count(host)? >= 2 {
            let exp_args = json!({
                "name": "sop_step_explode",
                "moves": explode_moves,
            });
            host.run_command("explode.create", &exp_args.to_string())?;
        } else {
            // `explode.create` is disabled below two occurrences; failing here would roll back
            // the ghosting and colours this call already applied, so report and carry on.
            explode_skipped = Some("explode needs two or more occurrences");
            explode_moves.clear();
        }
    }

    let mut show: Vec<&str> = params
        .historical_occurrences
        .iter()
        .chain(params.active_occurrences.iter().map(|a| &a.path))
        .map(String::as_str)
        .collect();
    show.sort_unstable();
    show.dedup();

    Ok(json!({
        "status": "isolated",
        "historical_count": params.historical_occurrences.len(),
        "active_count": params.active_occurrences.len(),
        "hidden_count": params.hidden_occurrences.len(),
        "exploded_count": explode_moves.len(),
        "explode_skipped": explode_skipped,
        // Show/hide is view state, which the host keeps across a run; the caller applies it.
        "visibility": {"hide": params.hidden_occurrences, "show": show},
    })
    .to_string())
}

/// How many occurrences the design has: each one is a child of the component it sits in.
fn occurrence_count<H: HostCommands>(host: &mut H) -> Result<usize, GuestError> {
    let raw = host.run_command("component.list", &json!({"compact": true}).to_string())?;
    let parsed: Value = serde_json::from_str(&raw).map_err(|e| GuestError::CommandFailed {
        command: "component.list".to_string(),
        reason: e.to_string(),
    })?;
    let components = parsed
        .get("components")
        .and_then(Value::as_array)
        .ok_or_else(|| GuestError::CommandFailed {
            command: "component.list".to_string(),
            reason: "reply has no `components`".to_string(),
        })?;
    Ok(components
        .iter()
        .filter_map(|c| c.get("children").and_then(Value::as_array))
        .map(Vec::len)
        .sum())
}

fn run_align_jig<H: HostCommands>(host: &mut H, params_json: &str) -> Result<String, GuestError> {
    let params: AlignJigParams =
        serde_json::from_str(params_json).map_err(|e| GuestError::InvalidInput {
            field: "params".to_string(),
            reason: e.to_string(),
        })?;

    if params.jig_body.trim().is_empty() {
        return Err(GuestError::InvalidInput {
            field: "jig_body".to_string(),
            reason: "jig_body must be non-empty".to_string(),
        });
    }
    if !params
        .matrix
        .iter()
        .flatten()
        .all(|x| x.is_finite() && x.abs() <= 1e7)
    {
        return Err(GuestError::InvalidInput {
            field: "matrix".to_string(),
            reason: "transform matrix must contain finite numbers".to_string(),
        });
    }
    if (params.matrix[3][0]).abs() > 1e-9
        || (params.matrix[3][1]).abs() > 1e-9
        || (params.matrix[3][2]).abs() > 1e-9
        || (params.matrix[3][3] - 1.0).abs() > 1e-9
    {
        return Err(GuestError::InvalidInput {
            field: "matrix".to_string(),
            reason: "bottom row of 4x4 homogeneous matrix must be [0, 0, 0, 1]".to_string(),
        });
    }

    let move_args = json!({
        "bodies": [params.jig_body],
        "matrix": params.matrix,
    });
    host.run_command("solid.move", &move_args.to_string())?;

    let mut measured_gap_mm: Option<f64> = None;
    if let Some(product_body) = &params.product_body
        && !product_body.trim().is_empty()
    {
        let measure_args = json!({
            "items": [
                {"type": "body", "name": params.jig_body},
                {"type": "body", "name": product_body}
            ]
        });
        let raw_measure = host.run_command("inspect.measure", &measure_args.to_string())?;
        let parsed: Value =
            serde_json::from_str(&raw_measure).map_err(|e| GuestError::CommandFailed {
                command: "inspect.measure".to_string(),
                reason: e.to_string(),
            })?;
        // Two items: `min` is the closest distance (mm), a plain number, as is `distance_mm`.
        let d = parsed
            .get("min")
            .and_then(Value::as_f64)
            .or_else(|| parsed.get("distance_mm").and_then(Value::as_f64))
            .ok_or_else(|| GuestError::CommandFailed {
                command: "inspect.measure".to_string(),
                reason: format!("no distance between `{}` and `{product_body}`", params.jig_body),
            })?;

        if d < params.min_clearance_mm || d > params.max_gap_mm {
            // Returning Err triggers host transaction rollback automatically!
            return Err(GuestError::InvalidInput {
                field: "clearance".to_string(),
                reason: format!(
                    "jig datum distance {d:.4} mm outside allowed [{:.4}, {:.4}] mm; rolling back transaction",
                    params.min_clearance_mm, params.max_gap_mm
                ),
            });
        }
        measured_gap_mm = Some(d);
    }

    Ok(json!({
        "status": "aligned",
        "jig_body": params.jig_body,
        "measured_gap_mm": measured_gap_mm,
    })
    .to_string())
}
