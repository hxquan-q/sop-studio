//! Pure safe business logic for `sop-authoring` (`isolate-step` & `align-jig`).
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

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

/// The exploded view `isolate-step` keeps for the step it last applied.
const EXPLODE_VIEW_NAME: &str = "sop_step_explode";

/// One placement, as `component.list` reports it: `component.list` lists under each component the
/// occurrences that place it, and each placement names the component it sits in.
struct Placement {
    id: u64,
    name: String,
    placed: u64,
    holder: u64,
}

/// A design nested deeper than this is refused rather than walked.
const MAX_PLACEMENT_DEPTH: usize = 64;
/// Enough paths to address every instance of a part in a real assembly; a design with more is
/// reported by the names the caller gave, unaddressed.
const MAX_PATHS: usize = 512;

/// What the names a step carries mean in the design, read once from `component.list`.
///
/// The engine has two sets of names: a body's own name (what `appearance.assign` takes and what a
/// STEP import leaves in the design) and the name a placement gives it (`Plate (Plate:2)`). Only
/// an occurrence id addresses one placement, so every name is resolved to one here before any
/// command runs: colouring goes by component, moving by occurrence.
#[derive(Default)]
struct DesignIndex {
    /// Placements in `component.list` order: the design's own first, then each component's.
    placements: Vec<Placement>,
    component_ids: BTreeMap<String, u64>,
    component_names: BTreeMap<u64, String>,
    body_components: BTreeMap<String, u64>,
}

/// A name resolved to what the engine can act on: what to colour, and the occurrences it places.
/// `appearance.assign` takes a component by name and a body by name, so both are kept as the
/// engine named them, not as the step wrote them.
struct Resolved {
    body: Option<String>,
    component: Option<String>,
    occurrences: Vec<u64>,
}

fn parse_reply(command: &str, raw: &str) -> Result<Value, GuestError> {
    serde_json::from_str(raw).map_err(|e| GuestError::CommandFailed {
        command: command.to_string(),
        reason: e.to_string(),
    })
}

fn malformed(reason: &str) -> GuestError {
    GuestError::CommandFailed {
        command: "component.list".to_string(),
        reason: format!("reply is missing {reason}"),
    }
}

impl DesignIndex {
    fn read<H: HostCommands>(host: &mut H) -> Result<Self, GuestError> {
        let raw = host.run_command(
            "component.list",
            &json!({"compact": true, "bodies": true}).to_string(),
        )?;
        let reply = parse_reply("component.list", &raw)?;
        let components = reply
            .get("components")
            .and_then(Value::as_array)
            .ok_or_else(|| malformed("`components`"))?;
        let mut index = DesignIndex::default();
        for node in components {
            let component = node
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| malformed("a component id"))?;
            if let Some(name) = node.get("name").and_then(Value::as_str) {
                index
                    .component_ids
                    .entry(name.to_string())
                    .or_insert(component);
                index
                    .component_names
                    .entry(component)
                    .or_insert_with(|| name.to_string());
            }
            for body in node
                .get("bodies")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                index
                    .body_components
                    .entry(body.to_string())
                    .or_insert(component);
            }
            for occurrence in node
                .get("occurrences")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = occurrence
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| malformed("an occurrence id"))?;
                index.placements.push(Placement {
                    id,
                    name: occurrence
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    placed: component,
                    holder: occurrence
                        .get("parent")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                });
            }
        }
        Ok(index)
    }

    /// The occurrence an id or a name picks; a name wins, as `explode.create` reads it.
    fn occurrence(&self, key: &str) -> Option<&Placement> {
        self.placements.iter().find(|p| p.name == key).or_else(|| {
            key.parse::<u64>()
                .ok()
                .and_then(|id| self.placements.iter().find(|p| p.id == id))
        })
    }

    fn placements_of(&self, component: u64) -> Vec<u64> {
        self.placements
            .iter()
            .filter(|p| p.placed == component)
            .map(|p| p.id)
            .collect()
    }

    /// Every path from the design root to a placement of `component`, as
    /// `browser.visibility {paths}` takes them: a component placed twice puts each of its
    /// occurrences in the world twice, so one occurrence id can stand for more than one path.
    fn paths_to(&self, component: u64) -> Result<Vec<Vec<u64>>, GuestError> {
        // Bail inside the recursion instead of materializing the full cross product first:
        // a wide, deeply nested design can enumerate millions of paths long before the
        // MAX_PATHS check in `extend_paths` would ever see them.
        let mut budget = MAX_PATHS + 1;
        self.paths_to_at(component, 0, &mut budget)
    }

    fn paths_to_at(
        &self,
        component: u64,
        depth: usize,
        budget: &mut usize,
    ) -> Result<Vec<Vec<u64>>, GuestError> {
        if component == 0 {
            return Ok(vec![Vec::new()]);
        }
        if depth > MAX_PLACEMENT_DEPTH {
            let name = self
                .component_names
                .get(&component)
                .map(String::as_str)
                .unwrap_or("a component");
            return Err(GuestError::InvalidInput {
                field: "component".to_string(),
                reason: format!("`{name}` is nested deeper than {MAX_PLACEMENT_DEPTH} placements"),
            });
        }
        let placements: Vec<&Placement> = self
            .placements
            .iter()
            .filter(|p| p.placed == component)
            .collect();
        if placements.is_empty() {
            return Err(GuestError::InvalidInput {
                field: "component".to_string(),
                reason: format!(
                    "`{}` is not placed in the design",
                    self.component_names
                        .get(&component)
                        .map(String::as_str)
                        .unwrap_or("?")
                ),
            });
        }
        let mut paths = Vec::new();
        for placement in placements {
            for path in self.paths_to_at(placement.holder, depth + 1, budget)? {
                let mut path = path;
                path.push(placement.id);
                paths.push(path);
                if *budget == 0 {
                    return Err(GuestError::InvalidInput {
                        field: "component".to_string(),
                        reason: format!(
                            "the design places these parts in more than {MAX_PATHS} instances; name one occurrence each"
                        ),
                    });
                }
                *budget -= 1;
            }
        }
        Ok(paths)
    }

    /// The paths of one occurrence, with the id it has inside its component appended.
    fn paths_of(&self, id: u64) -> Result<Vec<Vec<u64>>, GuestError> {
        let placement = self.placements.iter().find(|p| p.id == id).ok_or_else(|| {
            GuestError::InvalidInput {
                field: "occurrence".to_string(),
                reason: format!("no occurrence `{id}`"),
            }
        })?;
        let mut paths = self.paths_to(placement.holder)?;
        for path in &mut paths {
            path.push(id);
        }
        Ok(paths)
    }

    /// What `name` refers to: a placement's name or id, a component's name, or a body's name —
    /// a placed copy's world name (`KB (K:2)`) is looked through to the body it shows.
    fn resolve<H: HostCommands>(
        &self,
        host: &mut H,
        name: &str,
        field: &str,
    ) -> Result<Resolved, GuestError> {
        let key = name.trim();
        if key.is_empty() {
            return Err(GuestError::InvalidInput {
                field: field.to_string(),
                reason: "must be non-empty".to_string(),
            });
        }
        if let Some(placement) = self.occurrence(key) {
            return Ok(Resolved {
                body: None,
                component: self.component_names.get(&placement.placed).cloned(),
                occurrences: vec![placement.id],
            });
        }
        if let Some(&component) = self.component_ids.get(key) {
            return Ok(Resolved {
                body: None,
                component: self.component_names.get(&component).cloned(),
                occurrences: self.placements_of(component),
            });
        }
        if let Some(&component) = self.body_components.get(key) {
            return Ok(Resolved {
                body: Some(key.to_string()),
                component: None,
                occurrences: self.placements_of(component),
            });
        }
        if let Some(definition) = world_body_definition(host, key)?
            && definition != key
            && let Some(&component) = self.body_components.get(&definition)
        {
            return Ok(Resolved {
                body: Some(definition),
                component: None,
                occurrences: self.placements_of(component),
            });
        }
        Err(self.unresolved(field, key))
    }

    fn unresolved(&self, field: &str, name: &str) -> GuestError {
        let candidates: Vec<&str> = self
            .placements
            .iter()
            .map(|p| p.name.as_str())
            .take(8)
            .collect();
        let hint = if candidates.is_empty() {
            "the design has no placed occurrences".to_string()
        } else {
            format!("placed occurrences include {}", candidates.join(", "))
        };
        GuestError::InvalidInput {
            field: field.to_string(),
            reason: format!(
                "`{name}` is not a body, component or occurrence of this design; {hint}"
            ),
        }
    }

    /// The component a resolved colour lands on when colouring it reaches more than one copy:
    /// the engine colours a component or a body definition, never one placement. A part placed
    /// once has nothing to warn about, so it is not reported.
    fn wide_color(&self, resolved: &Resolved) -> Option<String> {
        let component = match (&resolved.component, &resolved.body) {
            (Some(name), _) => self.component_ids.get(name).copied(),
            (None, Some(body)) => self.body_components.get(body).copied(),
            (None, None) => None,
        }?;
        if self.placements_of(component).len() < 2 {
            return None;
        }
        self.component_names.get(&component).cloned()
    }

    fn occurrence_names(&self, occurrences: &[u64]) -> Vec<&str> {
        occurrences
            .iter()
            .filter_map(|id| self.placements.iter().find(|p| p.id == *id))
            .map(|p| p.name.as_str())
            .collect()
    }
}

/// Collects the paths an occurrence stands for, refusing a design too wide to address by path.
fn extend_paths(into: &mut Vec<Vec<u64>>, paths: Vec<Vec<u64>>) -> Result<(), GuestError> {
    into.extend(paths);
    if into.len() > MAX_PATHS {
        return Err(GuestError::InvalidInput {
            field: "component".to_string(),
            reason: format!(
                "the design places these parts in more than {MAX_PATHS} instances; name one occurrence each"
            ),
        });
    }
    Ok(())
}

/// The body a world name shows (`Plate (Plate:2)` is `Plate`), by asking what the design holds.
fn world_body_definition<H: HostCommands>(
    host: &mut H,
    name: &str,
) -> Result<Option<String>, GuestError> {
    let raw = host.run_command("inspect.measure", &json!({"names_only": true}).to_string())?;
    let reply = parse_reply("inspect.measure", &raw)?;
    Ok(reply
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|b| b.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|b| b.get("definition").and_then(Value::as_str))
        .map(str::to_string))
}

fn run_isolate_step<H: HostCommands>(
    host: &mut H,
    params_json: &str,
) -> Result<String, GuestError> {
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
        if !item
            .explode_vec_mm
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 1e5)
        {
            return Err(GuestError::InvalidInput {
                field: "active_occurrences.explode_vec_mm".to_string(),
                reason: "explode vector must be finite millimetres".to_string(),
            });
        }
    }

    let index = DesignIndex::read(host)?;

    // Ghosting is document state (`doc.appearances`), so it survives the run; show/hide is view
    // state, which the host keeps for the caller, so it is only reported back below. The engine
    // colours a component or a body, never one placement; `component_colors` says where a
    // highlight covers every placement of a part.
    let mut ghost_bodies: Vec<String> = Vec::new();
    let mut ghost_components: Vec<String> = Vec::new();
    let mut component_colors: Vec<String> = Vec::new();
    let mut show_paths: Vec<Vec<u64>> = Vec::new();
    for (i, name) in params.historical_occurrences.iter().enumerate() {
        let resolved = index.resolve(host, name, &format!("historical_occurrences[{i}]"))?;
        if let Some(body) = &resolved.body
            && !ghost_bodies.contains(body)
        {
            ghost_bodies.push(body.clone());
        }
        if let Some(component) = &resolved.component
            && !ghost_components.contains(component)
        {
            ghost_components.push(component.clone());
        }
        if let Some(wide) = index.wide_color(&resolved)
            && !component_colors.contains(&wide)
        {
            component_colors.push(wide);
        }
        for id in &resolved.occurrences {
            extend_paths(&mut show_paths, index.paths_of(*id)?)?;
        }
    }
    if !ghost_bodies.is_empty() {
        let ghost_args = json!({
            "bodies": ghost_bodies,
            "color": "#CBD5E1",
            "opacity": 0.28,
        });
        host.run_command("appearance.assign", &ghost_args.to_string())?;
    }
    if !ghost_components.is_empty() {
        let ghost_args = json!({
            "components": ghost_components,
            "color": "#CBD5E1",
            "opacity": 0.28,
        });
        host.run_command("appearance.assign", &ghost_args.to_string())?;
    }

    let mut explode_moves: Vec<Value> = Vec::new();
    let mut explode_skipped: Option<String> = None;
    for (i, active) in params.active_occurrences.iter().enumerate() {
        let field = format!("active_occurrences[{i}].path");
        let resolved = index.resolve(host, &active.path, &field)?;
        let app_args = if let Some(body) = &resolved.body {
            json!({"bodies": [body], "color": active.color, "opacity": 1.0})
        } else if let Some(component) = &resolved.component {
            json!({"components": [component], "color": active.color, "opacity": 1.0})
        } else {
            return Err(GuestError::InvalidInput {
                field,
                reason: format!("`{}` resolves to nothing to colour", active.path),
            });
        };
        host.run_command("appearance.assign", &app_args.to_string())?;
        if let Some(wide) = index.wide_color(&resolved)
            && !component_colors.contains(&wide)
        {
            component_colors.push(wide);
        }
        for id in &resolved.occurrences {
            extend_paths(&mut show_paths, index.paths_of(*id)?)?;
        }

        let [dx, dy, dz] = active.explode_vec_mm;
        if dx * dx + dy * dy + dz * dz > 1e-9 {
            match resolved.occurrences.as_slice() {
                [occurrence] => explode_moves.push(json!({
                    "occurrence": occurrence,
                    "translate": [dx, dy, dz],
                })),
                [] => {
                    // A body of the design itself has no placement to move; say so rather than
                    // roll back the colours this call already applied.
                    if explode_skipped.is_none() {
                        explode_skipped = Some(format!(
                            "`{}` is a body of the design, not a placed occurrence, so it has nothing to explode",
                            active.path
                        ));
                    }
                }
                occurrences => {
                    return Err(GuestError::InvalidInput {
                        field,
                        reason: format!(
                            "`{}` places {} occurrences; name one of them (`{}`) to explode it",
                            active.path,
                            occurrences.len(),
                            index.occurrence_names(occurrences).join("`, `")
                        ),
                    });
                }
            }
        }
    }

    // Views keep the name they were made with, so a view this entry made before would make every
    // later lookup by name ambiguous; a stale one is deleted by its id. Its shown moves outlive
    // the view, so a step without an explode clears them rather than stay where the last step
    // left the parts.
    let list = parse_reply(
        "explode.list",
        &host.run_command("explode.list", &json!({}).to_string())?,
    )?;
    let stale: Vec<u64> = list
        .get("views")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|v| v.get("name").and_then(Value::as_str) == Some(EXPLODE_VIEW_NAME))
        .filter_map(|v| v.get("id").and_then(Value::as_u64))
        .collect();
    let had_stale = !stale.is_empty();
    for id in stale {
        host.run_command("explode.delete", &json!({ "view": id }).to_string())?;
    }

    let mut explode_view: Option<u64> = None;
    if explode_moves.is_empty() {
        if had_stale {
            host.run_command("explode.show", &json!({ "view": null }).to_string())?;
        }
    } else {
        let created = parse_reply(
            "explode.create",
            &host.run_command(
                "explode.create",
                &json!({"name": EXPLODE_VIEW_NAME, "moves": explode_moves}).to_string(),
            )?,
        )?;
        let id = created.get("view").and_then(Value::as_u64).ok_or_else(|| {
            GuestError::CommandFailed {
                command: "explode.create".to_string(),
                reason: "reply has no view id".to_string(),
            }
        })?;
        // `explode.create` only stores the view; showing it is what moves the parts, and the
        // pending moves it sets are committed with the document.
        host.run_command("explode.show", &json!({ "view": id }).to_string())?;
        explode_view = Some(id);
    }

    let mut hide_paths: Vec<Vec<u64>> = Vec::new();
    for (i, name) in params.hidden_occurrences.iter().enumerate() {
        let resolved = index.resolve(host, name, &format!("hidden_occurrences[{i}]"))?;
        for id in &resolved.occurrences {
            extend_paths(&mut hide_paths, index.paths_of(*id)?)?;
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
    show_paths.sort_unstable();
    show_paths.dedup();
    hide_paths.sort_unstable();
    hide_paths.dedup();

    Ok(json!({
        "status": "isolated",
        "historical_count": params.historical_occurrences.len(),
        "active_count": params.active_occurrences.len(),
        "hidden_count": params.hidden_occurrences.len(),
        "exploded_count": explode_moves.len(),
        "explode_view": explode_view,
        "explode_skipped": explode_skipped,
        "component_colors": component_colors,
        // Show/hide is view state, which the host keeps across a run; the caller applies it.
        // `paths` address one placement each; `hide`/`show` are the names as given.
        "visibility": {
            "hide": params.hidden_occurrences,
            "show": show,
            "hide_paths": hide_paths,
            "show_paths": show_paths,
        },
    })
    .to_string())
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
                reason: format!(
                    "no distance between `{}` and `{product_body}`",
                    params.jig_body
                ),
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
