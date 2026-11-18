//! Clean-room WebGPU/WebGL2 3D viewport wrapper (`apps/sop-viewport-web`).
//! Strictly isolated from `LICENSE-BRAND` crates (`ui-kit`, `look`, `theme`).
//! Enforces WebGPU `sample_count = 1` (Issue #11622) and routes all I/O through `solidcraft_io::vfs`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_viewport::{Camera, UpAxis};

/// Mandatory WebGPU MSAA sample count for cross-browser surface compatibility (Issue #11622).
pub const WEBGPU_MSAA_SAMPLE_COUNT: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ViewportPipelineConfig {
    pub width: u32,
    pub height: u32,
    pub sample_count: u32,
}

impl ViewportPipelineConfig {
    pub fn new_msaa1(width: u32, height: u32) -> Result<Self, String> {
        Self::with_samples(width, height, WEBGPU_MSAA_SAMPLE_COUNT)
    }

    pub fn with_samples(width: u32, height: u32, sample_count: u32) -> Result<Self, String> {
        if sample_count != WEBGPU_MSAA_SAMPLE_COUNT {
            return Err(format!(
                "WebGPU pipeline sample_count must be {WEBGPU_MSAA_SAMPLE_COUNT} (got {sample_count})"
            ));
        }
        if !(64..=8192).contains(&width) || !(64..=8192).contains(&height) {
            return Err("viewport dimensions must be in 64..=8192".to_string());
        }
        Ok(Self {
            width,
            height,
            sample_count,
        })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct StepVisualActive {
    pub path: String,
    pub color: String,
}

/// The view state one SOP step shows: which parts are ghosted, which are active, which are hidden.
///
/// `historical_occurrences`, `active_occurrences[*].path` and `hidden_occurrences` are names the
/// engine resolves against the design (a body's name, a component's name, or one placement's name
/// such as `Plate:2`); a name addresses every placement of that part. `show_paths`/`hide_paths`
/// carry the occurrence paths (`[[occ_id, ...]]`) `plugin.run isolate-step` replies with, which
/// each address one placement. Hides apply before shows, so an entry listed in both ends up
/// visible.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct StepVisualState {
    #[serde(default)]
    pub historical_occurrences: Vec<String>,
    #[serde(default)]
    pub active_occurrences: Vec<StepVisualActive>,
    #[serde(default)]
    pub hidden_occurrences: Vec<String>,
    /// Placements to keep hidden, by occurrence path (root first).
    #[serde(default)]
    pub hide_paths: Vec<Vec<u64>>,
    /// Placements to keep shown, by occurrence path (root first).
    #[serde(default)]
    pub show_paths: Vec<Vec<u64>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ViewportCameraDto {
    pub target: [f64; 3],
    pub yaw: f64,
    pub pitch: f64,
    #[serde(default)]
    pub roll: f64,
    pub distance: f64,
    #[serde(default)]
    pub fov: f64,
    #[serde(default)]
    pub up: Option<String>,
}

pub struct SopViewportCore {
    session: Session,
    camera: Camera,
    pipeline: ViewportPipelineConfig,
    pick_counter: u32,
}

impl SopViewportCore {
    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        let pipeline = ViewportPipelineConfig::new_msaa1(width, height)?;
        Ok(Self {
            session: Session::default(),
            camera: Camera::default(),
            pipeline,
            pick_counter: 0,
        })
    }

    pub fn pipeline(&self) -> ViewportPipelineConfig {
        self.pipeline
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    /// Loads `.sc` or `.step` scene bytes solely through `solidcraft_io::vfs` (never `std::fs`).
    pub fn load_scene_bytes(&mut self, virtual_filename: &str, bytes: &[u8]) -> Result<Value, String> {
        let clean_name = virtual_filename
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty() && !s.contains(".."))
            .unwrap_or("scene.step");
        let vfs_path = if cfg!(target_arch = "wasm32") {
            format!("sop_vfs/{clean_name}")
        } else {
            let mut tmp = solidcraft_io::vfs::temp_dir();
            tmp.push(format!("sop_vfs_{clean_name}"));
            tmp.to_string_lossy().into_owned()
        };
        solidcraft_io::vfs::write(&vfs_path, bytes).map_err(|e| e.to_string())?;
        self.session
            .execute("doc.open", &json!({ "path": vfs_path }))
            .map_err(|e| e.to_string())
    }

    pub fn set_camera_json(&mut self, camera_json: &str) -> Result<(), String> {
        let dto: ViewportCameraDto = serde_json::from_str(camera_json).map_err(|e| e.to_string())?;
        if !dto.target.iter().all(|v| v.is_finite())
            || !dto.yaw.is_finite()
            || !dto.pitch.is_finite()
            || !dto.distance.is_finite()
            || dto.distance <= 0.0
            || !dto.fov.is_finite()
            || !(0.0..std::f64::consts::PI).contains(&dto.fov)
        {
            return Err("invalid camera parameters".to_string());
        }
        let up = match dto.up.as_deref() {
            Some("y") | Some("Y") => UpAxis::Y,
            _ => UpAxis::Z,
        };
        let mut cam = Camera {
            yaw: dto.yaw,
            pitch: dto.pitch.clamp(-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2),
            roll: dto.roll,
            distance: dto.distance,
            fov: dto.fov,
            up,
            ..Camera::default()
        };
        cam.target.x = dto.target[0];
        cam.target.y = dto.target[1];
        cam.target.z = dto.target[2];
        self.camera = cam;
        Ok(())
    }

    pub fn apply_step_state_json(&mut self, state_json: &str) -> Result<Value, String> {
        let state: StepVisualState = serde_json::from_str(state_json).map_err(|e| e.to_string())?;
        // A step of an assembly addresses placements: `plugin.run isolate-step` replies with their
        // paths, and a path is the only thing `browser.visibility` takes that means one copy. A
        // design without assemblies has one placement per body, so its names go to `items`
        // instead; a name a placed model knows (`KB (K:2)`) also works there. A mixed step lists
        // both, and one call cannot carry `items` and `paths` at once, so they go as two calls —
        // each only changes what it lists, so the two accumulate.
        if !state.hide_paths.is_empty() {
            self.set_visibility(false, &json!({ "paths": state.hide_paths }))?;
        }
        if !state.hidden_occurrences.is_empty() {
            self.set_visibility(false, &json!({ "items": state.hidden_occurrences }))?;
        }
        if !state.show_paths.is_empty() {
            self.set_visibility(true, &json!({ "paths": state.show_paths }))?;
        }
        if !state.historical_occurrences.is_empty() {
            self.set_visibility(true, &json!({ "items": state.historical_occurrences }))?;
        }
        for name in &state.historical_occurrences {
            self.assign_part_color(name, "#CBD5E1", 0.28)?;
        }
        for act in &state.active_occurrences {
            self.assign_part_color(&act.path, &act.color, 1.0)?;
        }
        Ok(json!({
            "applied": true,
            "sample_count": self.pipeline.sample_count
        }))
    }

    fn set_visibility(&mut self, visible: bool, target: &Value) -> Result<(), String> {
        let mut args = target.clone();
        if let Some(object) = args.as_object_mut() {
            object.insert("visible".into(), Value::Bool(visible));
        }
        self.session
            .execute("browser.visibility", &args)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Colours one part named as a step names it. `bodies` covers a body's name and a placed
    /// copy's world name (`PlateBody (Plate:2)`): the engine maps the world name to the body its
    /// component defines before the handler validates it (`engine/src/frames.rs`). A bare
    /// placement name (`Plate:2`) names no body, so it falls through to `components`, which takes
    /// a placement's name for the component it shows (`component_or_placement`); the colour then
    /// reaches every placement of that part, which is all the engine offers. A name both refuse
    /// names nothing in this design, and the error says what each made of it.
    fn assign_part_color(&mut self, name: &str, color: &str, opacity: f64) -> Result<(), String> {
        let as_body = json!({ "bodies": [name], "color": color, "opacity": opacity });
        match self.session.execute("appearance.assign", &as_body) {
            Ok(_) => Ok(()),
            Err(body_error) => {
                let as_component =
                    json!({ "components": [name], "color": color, "opacity": opacity });
                self.session
                    .execute("appearance.assign", &as_component)
                    .map(|_| ())
                    .map_err(|component_error| {
                        format!(
                            "`{name}` is neither a body ({body_error}) nor a component or placement ({component_error})"
                        )
                    })
            }
        }
    }

    /// Casts an exact B-Rep ray through pixel `(x, y)` and returns structured pick chip `«N: Body/Face [x,y,z]»`.
    pub fn pick_at_pixel(&mut self, x: f64, y: f64) -> Result<Option<String>, String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("pixel coordinates must be finite".to_string());
        }
        let w = f64::from(self.pipeline.width);
        let h = f64::from(self.pipeline.height);
        let (origin, dir) = self.camera.ray(x, y, w, h);
        let res = self
            .session
            .execute(
                "view.pick",
                &json!({
                    "rays": [{
                        "origin": [origin.x, origin.y, origin.z],
                        "dir": [dir.x, dir.y, dir.z]
                    }]
                }),
            )
            .map_err(|e| e.to_string())?;

        let Some(hit) = res
            .get("hits")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .filter(|v| !v.is_null())
        else {
            return Ok(None);
        };

        let body = hit.get("body").and_then(Value::as_str).unwrap_or("Body");
        let face = hit.get("face").and_then(Value::as_u64).unwrap_or(0);
        let pt = hit.get("point").and_then(Value::as_array);
        let coord_of = |idx: usize| -> f64 {
            pt.and_then(|arr| arr.get(idx))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        };
        self.pick_counter = self.pick_counter.saturating_add(1);
        Ok(Some(format!(
            "«{}: {body}/Face#{face} [{:.2},{:.2},{:.2}]»",
            self.pick_counter,
            coord_of(0),
            coord_of(1),
            coord_of(2)
        )))
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_bridge {
    use super::SopViewportCore;
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    pub struct SopViewportHandle {
        inner: SopViewportCore,
    }

    #[wasm_bindgen]
    impl SopViewportHandle {
        #[wasm_bindgen(constructor)]
        pub fn new(width: u32, height: u32) -> Result<SopViewportHandle, JsValue> {
            let inner = SopViewportCore::new(width, height).map_err(|e| JsValue::from_str(&e))?;
            Ok(Self { inner })
        }

        #[wasm_bindgen(js_name = loadScene)]
        pub fn load_scene(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
            let val = self
                .inner
                .load_scene_bytes("scene.sc", bytes)
                .map_err(|e| JsValue::from_str(&e))?;
            Ok(val.to_string())
        }

        #[wasm_bindgen(js_name = applyStepState)]
        pub fn apply_step_state(&mut self, state_json: &str) -> Result<String, JsValue> {
            let val = self
                .inner
                .apply_step_state_json(state_json)
                .map_err(|e| JsValue::from_str(&e))?;
            Ok(val.to_string())
        }

        #[wasm_bindgen(js_name = setCamera)]
        pub fn set_camera(&mut self, camera_json: &str) -> Result<(), JsValue> {
            self.inner
                .set_camera_json(camera_json)
                .map_err(|e| JsValue::from_str(&e))
        }

        #[wasm_bindgen(js_name = pickAtPixel)]
        pub fn pick_at_pixel(&mut self, x: f64, y: f64) -> Result<Option<String>, JsValue> {
            self.inner
                .pick_at_pixel(x, y)
                .map_err(|e| JsValue::from_str(&e))
        }
    }

    #[wasm_bindgen(js_name = installWindowSopViewport)]
    pub fn install_window_sop_viewport(width: u32, height: u32) -> Result<(), JsValue> {
        let win = web_sys::window().ok_or_else(|| JsValue::from_str("missing browser window"))?;
        let handle = SopViewportHandle::new(width, height)?;
        js_sys::Reflect::set(
            &win,
            &JsValue::from_str("sopViewport"),
            &JsValue::from(handle),
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn enforces_msaa_sample_count_one() {
        assert!(ViewportPipelineConfig::with_samples(1280, 720, 1).is_ok());
        assert!(ViewportPipelineConfig::with_samples(1280, 720, 4).is_err());
        assert!(ViewportPipelineConfig::with_samples(1280, 720, 0).is_err());
    }

    #[test]
    fn exact_brep_pick_chip_and_step_isolation() {
        let mut vp = SopViewportCore::new(1000, 800).unwrap();
        vp.session_mut()
            .execute(
                "solid.box",
                &json!({
                    "length": 50.0,
                    "width": 20.0,
                    "height": 30.0,
                    "corner": [-25.0, -10.0, -15.0],
                    "name": "CavityHousing",
                    "body_name": "CavityHousing"
                }),
            )
            .unwrap();
        vp.set_camera_json(
            r#"{"target":[0,0,0],"yaw":0.0,"pitch":0.0,"distance":200.0,"fov":0.0}"#,
        )
        .unwrap();
        vp.apply_step_state_json(
            r##"{"historical_occurrences":["CavityHousing"],"active_occurrences":[],"hidden_occurrences":[]}"##,
        )
        .unwrap();

        let chip = vp.pick_at_pixel(500.0, 400.0).unwrap().expect("center ray hits box");
        assert!(chip.starts_with("«1: CavityHousing/Face#"), "unexpected chip: {chip}");
        assert!(chip.ends_with('»'));

        let miss = vp.pick_at_pixel(10.0, 10.0).unwrap();
        assert!(miss.is_none());
    }

    /// A step of an assembly hides and shows one copy, which only an occurrence path addresses:
    /// `plugin.run isolate-step` replies with those paths, and they must reach the engine.
    #[test]
    fn step_state_paths_address_one_placement() {
        let mut vp = SopViewportCore::new(1000, 800).unwrap();
        let build = |vp: &mut SopViewportCore, cmd: &str, args: Value| {
            vp.session_mut().execute(cmd, &args).unwrap();
        };
        // The component is created first so the box lands inside it (the design's first part is
        // grounded, so `grounded: false` keeps the first occurrence movable).
        build(&mut vp, "component.create", json!({"name": "Plate", "grounded": false}));
        build(&mut vp, "solid.box", json!({"length": 20.0, "width": 20.0, "height": 5.0, "corner": [-10.0, -10.0, 0.0], "name": "PlateBody", "body_name": "PlateBody"}));
        build(&mut vp, "component.activate", json!({"component": "root"}));
        // A root-level body next to the placed copies: a step may address both at once.
        build(&mut vp, "solid.box", json!({"length": 8.0, "width": 8.0, "height": 8.0, "corner": [-40.0, -4.0, 0.0], "name": "RootBody", "body_name": "RootBody"}));
        let second = build_copy(&mut vp, "Plate", [30.0, 0.0, 0.0]);
        let placed = format!("PlateBody (Plate:2)");
        assert!(
            vp.session_mut()
                .execute("solid.move", &json!({"bodies": [placed], "translate": [30.0, 0.0, 20.0]}))
                .is_ok(),
            "the second copy must be distinguishable by its world name"
        );
        vp.set_camera_json(r#"{"target":[15,0,10],"yaw":0.0,"pitch":0.0,"distance":200.0,"fov":0.0}"#)
            .unwrap();

        vp.apply_step_state_json(&format!(
            r#"{{"hide_paths":[[{second}]],"show_paths":[],"historical_occurrences":[],"active_occurrences":[],"hidden_occurrences":["RootBody"]}}"#
        ))
        .unwrap();

        let hidden = vp.session().body_visible(&placed);
        assert!(!hidden, "the path must hide that one copy; paths given: [[{second}]]");
        // The mixed step must still hide the root body: paths and items are two calls,
        // not an either/or.
        assert!(
            !vp.session().body_visible("RootBody"),
            "items must also apply when paths are present"
        );
    }

    /// Copies the component `name` once, moved by `translate`, and returns the new occurrence's id.
    fn build_copy(vp: &mut SopViewportCore, name: &str, translate: [f64; 3]) -> u64 {
        vp.session_mut()
            .execute("occurrence.copy", &json!({"component": name, "translate": translate}))
            .unwrap()
            .get("occurrence")
            .and_then(Value::as_u64)
            .expect("occurrence.copy replies with the new occurrence id")
    }
}
