//! Clean-room bridge exposing `inspect.project_points` on [`solidcraft_engine::Session`].
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_engine::Session;

pub const PROJECT_POINTS_CMD: &str = "inspect.project_points";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BridgeCamera {
    pub target: [f64; 3],
    pub yaw: f64,
    pub pitch: f64,
    #[serde(default)]
    pub roll: f64,
    pub distance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fov: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct BridgeViewport {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
pub struct BridgeBboxMm {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BridgeAnchor {
    pub id: String,
    pub world_point: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox_mm: Option<BridgeBboxMm>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_body: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BridgeProjectRequest {
    pub camera: BridgeCamera,
    pub viewport: BridgeViewport,
    pub anchors: Vec<BridgeAnchor>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BridgeProjectedAnchor {
    pub id: String,
    pub pixel: [f64; 2],
    #[serde(default)]
    pub pixel_bbox: Option<[f64; 4]>,
    pub depth_mm: f64,
    pub visible: bool,
    pub occluding_body: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct BridgeProjectResponse {
    pub projected: Vec<BridgeProjectedAnchor>,
}

/// Executes read-only `inspect.project_points` against exact B-Rep geometry in `session`.
pub fn project_points(
    session: &mut Session,
    request: &BridgeProjectRequest,
) -> Result<BridgeProjectResponse, String> {
    let raw_params: Value = serde_json::to_value(request).map_err(|e| e.to_string())?;
    let raw_out = session
        .execute(PROJECT_POINTS_CMD, &raw_params)
        .map_err(|e| e.to_string())?;
    serde_json::from_value(raw_out).map_err(|e| e.to_string())
}

/// Executes `inspect.project_points` from untrusted JSON without ever panicking.
pub fn project_points_untrusted(session: &mut Session, raw_params: &Value) -> Result<Value, String> {
    session
        .execute(PROJECT_POINTS_CMD, raw_params)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sop_project_hostile_params_never_panic() {
        let mut session = Session::default();
        let hostile_inputs = [
            json!(null),
            json!("not-an-object"),
            json!({}),
            json!({
                "camera": {"target": [0, 0, 0], "yaw": 0.0, "pitch": 0.0, "distance": 0.0},
                "viewport": {"width": 1024, "height": 768},
                "anchors": [{"id": "a1", "world_point": [0, 0, 0]}]
            }),
            json!({
                "camera": {"target": [0, 0, 0], "yaw": 1e9, "pitch": 0.0, "distance": 200.0},
                "viewport": {"width": 1024, "height": 768},
                "anchors": [{"id": "a1", "world_point": [0, 0, 0]}]
            }),
            json!({
                "camera": {"target": [0, 0, 0], "yaw": 0.0, "pitch": 0.0, "distance": 200.0},
                "viewport": {"width": 32, "height": 768},
                "anchors": [{"id": "a1", "world_point": [0, 0, 0]}]
            }),
            json!({
                "camera": {"target": [0, 0, 0], "yaw": 0.0, "pitch": 0.0, "distance": 200.0},
                "viewport": {"width": 1024, "height": 768},
                "anchors": []
            }),
            json!({
                "camera": {"target": [0, 0, 0], "yaw": 0.0, "pitch": 0.0, "distance": 200.0, "up": "diagonal"},
                "viewport": {"width": 1024, "height": 768},
                "anchors": [{"id": "a1", "world_point": [0, 0, 0]}]
            }),
        ];
        for bad_json in hostile_inputs {
            assert!(project_points_untrusted(&mut session, &bad_json).is_err());
        }
    }

    #[test]
    fn sop_project_exact_brep_cylinder_occlusion_and_target_body_filter() {
        let mut session = Session::default();
        // Cavity wall between camera (at y = -250 looking +Y) and rear pin (at y = +30)
        session
            .execute(
                "solid.cylinder",
                &json!({
                    "radius": 20.0,
                    "height": 12.0,
                    "base": [0.0, -30.0, -6.0],
                    "axis": "Z",
                    "name": "CavityWall",
                    "body_name": "CavityWall"
                }),
            )
            .unwrap();

        let req = BridgeProjectRequest {
            camera: BridgeCamera {
                target: [0.0, 0.0, 0.0],
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
                distance: 250.0,
                fov: Some(0.0),
                up: Some("z".to_string()),
            },
            viewport: BridgeViewport {
                width: 1200,
                height: 900,
            },
            anchors: vec![
                BridgeAnchor {
                    id: "occluded_bore".to_string(),
                    world_point: [0.0, 30.0, 0.0],
                    bbox_mm: None,
                    target_body: None,
                },
                BridgeAnchor {
                    id: "front_surface_point".to_string(),
                    world_point: [0.0, -50.0, 0.0],
                    bbox_mm: Some(BridgeBboxMm {
                        min: [-5.0, -50.0, -5.0],
                        max: [5.0, -45.0, 5.0],
                    }),
                    target_body: Some("CavityWall".to_string()),
                },
                BridgeAnchor {
                    id: "unobstructed_flange".to_string(),
                    world_point: [55.0, 15.0, 0.0],
                    bbox_mm: None,
                    target_body: None,
                },
            ],
        };

        let resp = project_points(&mut session, &req).unwrap();
        assert_eq!(resp.projected.len(), 3);

        let p0 = &resp.projected[0];
        assert!(!p0.visible);
        assert_eq!(p0.occluding_body.as_deref(), Some("CavityWall"));
        assert!((p0.pixel[0] - 600.0).abs() < 1e-6);
        assert!((p0.pixel[1] - 450.0).abs() < 1e-6);

        let p1 = &resp.projected[1];
        assert!(p1.visible);
        assert!(p1.occluding_body.is_none());
        assert!(p1.pixel_bbox.is_some());

        let p2 = &resp.projected[2];
        assert!(p2.visible);
        assert!(p2.occluding_body.is_none());
        assert!(p2.pixel[0] > 600.0);
    }
}
