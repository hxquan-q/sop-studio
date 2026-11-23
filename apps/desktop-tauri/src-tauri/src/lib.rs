//! Tauri v2 offline desktop shell (`apps/desktop-tauri/src-tauri`).
//!
//! The web frontend talks to the orchestrator over loopback HTTP + WebSocket. This process starts
//! `sop-orchestrator` as a sidecar on a free port with a per-launch bearer token, reports both to
//! the frontend through `get_sidecar_endpoint`, and kills the child tree on exit so a
//! `solidcraft-cli` it spawned never outlives the window.

use std::ffi::OsString;
use std::sync::Mutex;

use serde::Serialize;
use tauri::path::BaseDirectory;
use tauri::{Manager, RunEvent};
use tauri_plugin_shell::process::{CommandChild, CommandEvent};
use tauri_plugin_shell::ShellExt;

/// The endpoint the frontend needs to reach the orchestrator.
#[derive(Clone, Debug, Serialize)]
pub struct SidecarBootstrap {
    pub port: u16,
    pub token: String,
}

/// The running sidecar, kept so exiting the app can kill it.
#[derive(Default)]
pub struct Orchestrator {
    child: Mutex<Option<CommandChild>>,
    endpoint: Mutex<Option<SidecarBootstrap>>,
}

impl Orchestrator {
    /// The endpoint the frontend asked for, once the sidecar has printed its port.
    fn endpoint(&self) -> Result<SidecarBootstrap, String> {
        self.endpoint
            .lock()
            .map_err(|_| "sidecar state is poisoned".to_string())?
            .clone()
            .ok_or_else(|| "sop-orchestrator did not report a port yet".to_string())
    }

    fn stop(&self) {
        if let Ok(mut child) = self.child.lock()
            && let Some(c) = child.take()
        {
            let _ = c.kill();
        }
    }
}

/// A token the frontend accepts: 8+ characters, no whitespace (see `apps/web/src/lib/transport.ts`).
fn launch_token() -> String {
    use rand::Rng;
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut rng = rand::thread_rng();
    (0..40)
        .map(|_| {
            let i = rng.gen_range(0..ALPHABET.len());
            char::from(ALPHABET.get(i).copied().unwrap_or(b'x'))
        })
        .collect()
}

/// Reads the port the orchestrator printed on stdout: `sop-orchestrator listening on http://127.0.0.1:PORT`.
fn parse_listening_port(line: &str) -> Option<u16> {
    let (_, port) = line.rsplit_once(':')?;
    port.trim().parse::<u16>().ok().filter(|p| *p >= 1)
}

/// Arguments that enable the STP + routing + BOM import: the bundled `sop-cli` and `solidcraft-cli`
/// sidecars sit next to this executable, the workbook template is a bundle resource, and uploads and
/// exports go under the app data directory.
fn ingest_args(app: &tauri::App) -> Result<Vec<OsString>, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate the app executable: {e}"))?;
    let exe_dir = exe.parent().ok_or("the app executable has no parent directory")?;
    let sidecar = |name: &str| exe_dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let template = app
        .path()
        .resolve("templates/sop_station.xlsx", BaseDirectory::Resource)
        .map_err(|e| format!("cannot resolve the SOP template: {e}"))?;
    let work_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("cannot resolve the app data directory: {e}"))?
        .join("work");
    std::fs::create_dir_all(&work_dir).map_err(|e| format!("cannot create {}: {e}", work_dir.display()))?;
    Ok(vec![
        "--sop-cli".into(),
        sidecar("sop-cli").into(),
        "--sop-template".into(),
        template.into(),
        "--solidcraft-bin".into(),
        sidecar("solidcraft-cli").into(),
        "--work-dir".into(),
        work_dir.into(),
    ])
}

#[tauri::command]
fn get_sidecar_endpoint(state: tauri::State<'_, Orchestrator>) -> Result<SidecarBootstrap, String> {
    state.endpoint()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .manage(Orchestrator::default())
        .invoke_handler(tauri::generate_handler![get_sidecar_endpoint]);

    let app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("SOP Studio could not start: {error}");
            return;
        }
    };

    // The sidecar name is bare here: `tauri.conf.json`'s `externalBin` entry is
    // `binaries/sop-orchestrator`, and Tauri resolves the platform suffix itself.
    let token = launch_token();
    let ingest = match ingest_args(&app) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("SOP Studio could not prepare the import pipeline: {error}");
            return;
        }
    };
    let spawn = app
        .shell()
        .sidecar("sop-orchestrator")
        .and_then(|c| {
            // Without a process group, killing on exit terminates only the orchestrator itself
            // and any solidcraft-cli it spawned keeps running (spec 06: no leaked GPU memory).
            c.set_process_group(true)
                .args(["--serve", "--port", "0", "--auth-token", &token])
                .args(ingest)
                .spawn()
        });
    let (mut events, child) = match spawn {
        Ok(spawned) => spawned,
        Err(error) => {
            eprintln!("SOP Studio could not start sop-orchestrator: {error}");
            return;
        }
    };

    {
        let state = app.state::<Orchestrator>();
        if let Ok(mut slot) = state.child.lock() {
            *slot = Some(child);
        }
    }

    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        let token = token.clone();
        while let Some(event) = events.recv().await {
            match event {
                CommandEvent::Stdout(bytes) => {
                    let line = String::from_utf8_lossy(&bytes);
                    let Some(port) = parse_listening_port(&line) else { continue };
                    let state = handle.state::<Orchestrator>();
                    if let Ok(mut slot) = state.endpoint.lock()
                        && slot.is_none()
                    {
                        *slot = Some(SidecarBootstrap { port, token: token.clone() });
                    }
                }
                CommandEvent::Stderr(bytes) => {
                    eprintln!("sop-orchestrator: {}", String::from_utf8_lossy(&bytes).trim_end());
                }
                CommandEvent::Terminated(payload) => {
                    eprintln!("sop-orchestrator exited: {payload:?}");
                    let state = handle.state::<Orchestrator>();
                    if let Ok(mut slot) = state.endpoint.lock() {
                        *slot = None;
                    }
                    break;
                }
                _ => {}
            }
        }
    });

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            handle.state::<Orchestrator>().stop();
        }
    });
}
