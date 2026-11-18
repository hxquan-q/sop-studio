#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;
use serde_json::{Value, json};
use solidcraft_engine::Session;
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
    let approval = inspect["approval"].as_str().expect("approval hash").to_string();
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
        .execute("appearance.chain", &json!({"target": {"body": "BaseHousing"}}))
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
        .execute("browser.visibility", &json!({"visible": true, "items": ["JigPlate"]}))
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
