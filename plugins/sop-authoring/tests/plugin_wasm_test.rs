#![cfg(not(target_arch = "wasm32"))]

use serde_json::{Value, json};
use solidcraft_engine::Session;
use std::path::PathBuf;
use wasmparser::{Parser, Payload};

fn plugin_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn component_has_zero_wasi_or_network_imports_and_valid_manifest() {
    let dir = plugin_dir();
    let pkg = solidcraft_engine::plugin::read_package(&dir.to_string_lossy())
        .expect("read_package must validate plugin.json and sop-authoring.wasm");
    assert_eq!(pkg.manifest.id, "sop-authoring");
    assert_eq!(pkg.manifest.capabilities, vec!["commands@0.1".to_string()]);
    assert!(!pkg.component.is_empty());

    let mut import_names = Vec::new();
    for payload in Parser::new(0).parse_all(&pkg.component) {
        if let Payload::ComponentImportSection(reader) = payload.expect("valid component binary") {
            for imp in reader {
                let imp = imp.expect("valid component import");
                import_names.push(imp.name.0.to_string());
            }
        }
    }
    assert!(
        !import_names.is_empty(),
        "expected craft:plugin@0.1.0 imports"
    );
    for name in &import_names {
        let lower = name.to_ascii_lowercase();
        assert!(
            !lower.contains("wasi"),
            "forbidden WASI import detected in component: {name}"
        );
        assert!(
            !lower.contains("socket") && !lower.contains("http") && !lower.contains("net"),
            "forbidden network import detected in component: {name}"
        );
        // wit-component decomposes an exported interface into `import-type-*` aliases and
        // `import-func-*` export shims; both re-import only what this component exports.
        assert!(
            name.starts_with("craft:plugin/") || name.starts_with("import-"),
            "unexpected non-craft import: {name}"
        );
    }
}

#[test]
fn wasm_plugin_executes_isolate_step_and_rolls_back_out_of_tolerance_jig() {
    let dir = plugin_dir();
    let mut session = Session::default();

    // Create two B-Rep bodies: BaseHousing at z in [0, 10] and JigPlate at z in [20, 25]
    session
        .execute(
            "solid.box",
            &json!({
                "length": 40.0,
                "width": 40.0,
                "height": 10.0,
                "corner": [-20.0, -20.0, 0.0],
                "name": "BaseHousing",
                "body_name": "BaseHousing"
            }),
        )
        .unwrap();
    session
        .execute(
            "solid.box",
            &json!({
                "length": 30.0,
                "width": 30.0,
                "height": 5.0,
                "corner": [-15.0, -15.0, 20.0],
                "name": "JigPlate",
                "body_name": "JigPlate"
            }),
        )
        .unwrap();
    session
        .execute(
            "solid.cylinder",
            &json!({
                "radius": 2.0,
                "height": 8.0,
                "base": [0.0, 0.0, 10.0],
                "axis": "Z",
                "name": "ScrewM4",
                "body_name": "ScrewM4"
            }),
        )
        .unwrap();

    let inspect: Value = session
        .execute("plugin.inspect", &json!({"path": dir.to_string_lossy()}))
        .expect("plugin.inspect must succeed");
    let approval = inspect["approval"]
        .as_str()
        .expect("approval hash")
        .to_string();
    assert_eq!(inspect["within_host_limits"], true);

    // 1. Run `isolate-step`: ghost BaseHousing, highlight ScrewM4, hide JigPlate
    let iso_out = session
        .execute(
            "plugin.run",
            &json!({
                "path": dir.to_string_lossy(),
                "approval": approval,
                "entry": "isolate-step",
                "params": {
                    "historical_occurrences": ["BaseHousing"],
                    "active_occurrences": [
                        {"path": "ScrewM4", "color": "#E11D48", "explode_vec_mm": [0.0, 0.0, 20.0]}
                    ],
                    "hidden_occurrences": ["JigPlate"]
                }
            }),
        )
        .expect("plugin.run isolate-step must succeed");
    assert_eq!(iso_out["result"]["status"], "isolated");
    // Three plain bodies and no occurrences: `explode.create` is disabled there, so the step
    // reports the skip instead of failing the run and rolling back its ghosting and colours.
    assert_eq!(iso_out["result"]["exploded_count"], 0);
    assert!(
        iso_out["result"]["explode_skipped"].is_string(),
        "explode below two occurrences must be reported, not attempted: {iso_out}"
    );
    // Show/hide is view state: the host keeps its own across a `plugin.run`, so the reply
    // carries what the caller must apply. Ghosting and highlights are document state.
    assert_eq!(iso_out["result"]["visibility"]["hide"], json!(["JigPlate"]));
    assert_eq!(
        iso_out["result"]["visibility"]["show"],
        json!(["BaseHousing", "ScrewM4"])
    );
    assert!(session.body_visible("JigPlate"));
    let ghost = session
        .execute(
            "appearance.chain",
            &json!({"target": {"body": "BaseHousing"}}),
        )
        .unwrap();
    assert!(
        ghost.to_string().contains("#cbd5e1"),
        "historical body must be ghosted: {ghost}"
    );
    let active = session
        .execute("appearance.chain", &json!({"target": {"body": "ScrewM4"}}))
        .unwrap();
    assert!(
        active.to_string().contains("#e11d48"),
        "active body must take its step colour: {active}"
    );

    session
        .execute(
            "browser.visibility",
            &json!({"visible": false, "items": iso_out["result"]["visibility"]["hide"]}),
        )
        .unwrap();
    assert!(!session.body_visible("JigPlate"));

    // Make JigPlate visible again for datum alignment tests
    session
        .execute(
            "browser.visibility",
            &json!({"visible": true, "items": ["JigPlate"]}),
        )
        .unwrap();

    // 2. Hostile / out-of-tolerance jig move: leaves a 5 mm gap (> max_gap_mm 0.5 mm) -> MUST fail & roll back!
    let bad_align = session.execute(
        "plugin.run",
        &json!({
            "path": dir.to_string_lossy(),
            "approval": approval,
            "entry": "align-jig",
            "params": {
                "jig_body": "JigPlate",
                "product_body": "BaseHousing",
                "matrix": [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, -5.0],
                    [0.0, 0.0, 0.0, 1.0]
                ],
                "min_clearance_mm": -0.02,
                "max_gap_mm": 0.5
            }
        }),
    );
    assert!(
        bad_align.is_err(),
        "out-of-tolerance jig move must fail and roll back transaction"
    );

    // Verify rollback preserved JigPlate at original z = [20, 25] (distance to BaseHousing z=10 is still 10 mm!)
    let after_rollback = session
        .execute(
            "inspect.measure",
            &json!({
                "items": [
                    {"type": "body", "name": "JigPlate"},
                    {"type": "body", "name": "BaseHousing"}
                ]
            }),
        )
        .unwrap();
    let rollback_dist = after_rollback["min"].as_f64().unwrap();
    assert!(
        (rollback_dist - 10.0).abs() < 1e-4,
        "expected rollback distance 10.0 mm, got {rollback_dist}"
    );

    // 3. Valid flush mate: translate JigPlate by -9.9 mm -> 0.1 mm clearance (within [-0.02, 0.5] mm) -> commits!
    let good_align = session
        .execute(
            "plugin.run",
            &json!({
                "path": dir.to_string_lossy(),
                "approval": approval,
                "entry": "align-jig",
                "params": {
                    "jig_body": "JigPlate",
                    "product_body": "BaseHousing",
                    "matrix": [
                        [1.0, 0.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, -9.9],
                        [0.0, 0.0, 0.0, 1.0]
                    ],
                    "min_clearance_mm": -0.02,
                    "max_gap_mm": 0.5
                }
            }),
        )
        .expect("valid flush jig mate must succeed");
    assert_eq!(good_align["result"]["status"], "aligned");
}

/// One plate placed twice and one screw placed once: the two plate copies share a definition, so
/// the ghost reaches both while the explode must still address the screw's one placement.
#[test]
fn wasm_plugin_isolates_a_placed_part_by_occurrence() {
    let dir = plugin_dir();
    let mut session = Session::default();
    for (id, params) in [
        ("component.create", json!({"name": "Plate"})),
        (
            "solid.box",
            json!({"length": 40.0, "width": 20.0, "height": 3.0, "name": "PlateBox", "body_name": "PlateBody"}),
        ),
        ("component.activate", json!({"component": 0})),
        ("component.create", json!({"name": "Screw"})),
        (
            "solid.cylinder",
            json!({"radius": 2.0, "height": 8.0, "base": [0.0, 0.0, 3.0], "axis": "Z", "name": "ScrewCyl", "body_name": "ScrewBody"}),
        ),
        ("component.activate", json!({"component": 0})),
        // A component's body comes placed once; one copy gives the plate a second copy, and the
        // screw keeps its one placement, which the explode addresses by name.
        (
            "occurrence.copy",
            json!({"component": "Plate", "translate": [50.0, 0.0, 0.0]}),
        ),
    ] {
        session
            .execute(id, &params)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
    }

    let inspect: Value = session
        .execute("plugin.inspect", &json!({"path": dir.to_string_lossy()}))
        .expect("plugin.inspect must succeed");
    let approval = inspect["approval"]
        .as_str()
        .expect("approval hash")
        .to_string();

    let request = |translate_z: f64| {
        json!({
            "path": dir.to_string_lossy(),
            "approval": approval,
            "entry": "isolate-step",
            "params": {
                "historical_occurrences": ["Plate:2"],
                "active_occurrences": [
                    {"path": "Screw:1", "color": "#E11D48", "explode_vec_mm": [0.0, 0.0, translate_z]}
                ],
                "hidden_occurrences": ["Plate:2"]
            }
        })
    };

    let first = session
        .execute("plugin.run", &request(25.0))
        .expect("isolate-step must succeed on an assembly");
    assert_eq!(first["result"]["status"], "isolated");
    assert_eq!(first["result"]["exploded_count"], 1, "{first}");
    assert!(
        first["result"]["explode_view"].is_u64(),
        "the applied view is reported by id: {first}"
    );
    // Ghosting a placed part reaches its definition, so both copies take it; the reply names the
    // component it coloured instead of pretending one copy changed.
    assert_eq!(
        first["result"]["component_colors"],
        json!(["Plate"]),
        "the ghost is component-wide: {first}"
    );
    let ghost = session
        .execute(
            "appearance.chain",
            &json!({"target": {"body": "PlateBody"}}),
        )
        .unwrap();
    assert!(
        ghost.to_string().contains("#cbd5e1"),
        "the historical part's definition must ghost: {ghost}"
    );
    // Show/hide is view state, so the reply carries it; in an assembly it is addressed by the
    // placement paths the caller feeds `browser.visibility {paths}`.
    assert_eq!(first["result"]["visibility"]["hide"], json!(["Plate:2"]));
    let show_paths = first["result"]["visibility"]["show_paths"]
        .as_array()
        .expect("show paths");
    assert!(!show_paths.is_empty(), "{first}");

    // A second run replaces the view it made: views keep their name, so a leftover one would make
    // every later lookup by name ambiguous.
    let second = session
        .execute("plugin.run", &request(30.0))
        .expect("a second isolate-step must succeed");
    assert_eq!(second["result"]["exploded_count"], 1);
    let views = session.execute("explode.list", &json!({})).unwrap();
    let named: Vec<&Value> = views["views"]
        .as_array()
        .expect("view list")
        .iter()
        .filter(|v| v["name"] == json!("sop_step_explode"))
        .collect();
    assert_eq!(
        named.len(),
        1,
        "one view per name, not one per run: {views}"
    );
    assert_eq!(named[0]["id"], second["result"]["explode_view"], "{views}");
    assert_eq!(named[0]["moves"][0][1], json!([0.0, 0.0, 30.0]), "{views}");
    assert!(
        named[0]["moves"][0][0].is_u64(),
        "the view moves an occurrence id, not a name: {views}"
    );

    session
        .execute(
            "browser.visibility",
            &json!({"visible": false, "paths": show_paths}),
        )
        .unwrap();
    assert!(
        !session.body_visible("ScrewBody"),
        "hiding by placement path hides that copy"
    );
}
