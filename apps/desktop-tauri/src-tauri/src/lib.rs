//! SOP Studio 桌面外壳：在本机起 `/api` 服务，窗口加载 `apps/web` 的界面。
//!
//! 开发时界面来自 `devUrl`，服务固定在 5180 端口，由 vite 把 `/api` 转发过来；
//! 打包后服务绑定随机端口，界面文件从程序内嵌资源读出，窗口直接打开该地址。
//! 数据放在系统应用数据目录下的 `store`。程序旁随附 SolidCraft 时，新建项目可直接上传 STEP；
//! 随附 Rebon 时启用对话 Agent，模型服务设置和各对话的 Agent 档案放在 `chat`。

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sop_server::{AppState, Asset, ChatConfig, RebonLauncher, WebAssets};
use sop_store::Store;
use tauri::{
    AppHandle, AssetResolver, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent, Wry,
};

const DEV_API_PORT: u16 = 5180;
/// 窗口尺寸下限，与窗口最小尺寸一致。
const MIN_SIZE: (f64, f64) = (1024.0, 680.0);
/// 窗口尺寸上限，挡住损坏的存档。
const MAX_SIZE: (f64, f64) = (3840.0, 2160.0);
/// 窗口位置绝对值上限，挡住损坏的存档。
const POSITION_LIMIT: f64 = 32_000.0;
/// 窗口状态存档文件名，放在应用数据目录下。
const WINDOW_STATE_FILE: &str = "window-state.txt";

/// 上次关闭时的窗口位置、尺寸和最大化状态。
#[derive(Debug, Clone, Copy)]
struct WindowState {
    width: f64,
    height: f64,
    x: Option<f64>,
    y: Option<f64>,
    maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1440.0,
            height: 900.0,
            x: None,
            y: None,
            maximized: false,
        }
    }
}

impl WindowState {
    fn from_text(text: &str) -> Self {
        let mut state = Self::default();
        let mut x = None;
        let mut y = None;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "width" => {
                    if let Some(v) = parse_finite(value) {
                        state.width = v;
                    }
                }
                "height" => {
                    if let Some(v) = parse_finite(value) {
                        state.height = v;
                    }
                }
                "x" => x = parse_finite(value),
                "y" => y = parse_finite(value),
                "maximized" => state.maximized = value == "true",
                _ => {}
            }
        }
        state.width = state.width.clamp(MIN_SIZE.0, MAX_SIZE.0);
        state.height = state.height.clamp(MIN_SIZE.1, MAX_SIZE.1);
        if let (Some(x), Some(y)) = (x, y)
            && x.abs() <= POSITION_LIMIT
            && y.abs() <= POSITION_LIMIT
        {
            state.x = Some(x);
            state.y = Some(y);
        }
        state
    }

    fn to_text(self) -> String {
        let mut text = format!("width={}\nheight={}\n", self.width, self.height);
        if let (Some(x), Some(y)) = (self.x, self.y) {
            text.push_str(&format!("x={x}\ny={y}\n"));
        }
        text.push_str(&format!("maximized={}\n", self.maximized));
        text
    }
}

fn parse_finite(value: &str) -> Option<f64> {
    value.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn load_window_state(path: &Path) -> WindowState {
    match fs::read_to_string(path) {
        Ok(text) => WindowState::from_text(&text),
        Err(_) => WindowState::default(),
    }
}

fn save_window_state(path: &Path, state: &WindowState) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let text = state.to_text();
    let tmp = path.with_file_name(format!("{WINDOW_STATE_FILE}.tmp"));
    if fs::write(&tmp, &text).is_err() {
        return;
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::write(path, &text);
        let _ = fs::remove_file(&tmp);
    }
}

fn lock_state(tracker: &Mutex<WindowState>) -> WindowState {
    match tracker.lock() {
        Ok(guard) => *guard,
        Err(poisoned) => *poisoned.into_inner(),
    }
}

fn update_state(tracker: &Mutex<WindowState>, change: impl FnOnce(&mut WindowState)) {
    match tracker.lock() {
        Ok(mut guard) => change(&mut guard),
        Err(poisoned) => change(&mut poisoned.into_inner()),
    }
}

fn safe_scale(window: &WebviewWindow) -> f64 {
    window
        .scale_factor()
        .ok()
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0)
}

fn is_normal(window: &WebviewWindow) -> bool {
    matches!(window.is_maximized(), Ok(false)) && matches!(window.is_minimized(), Ok(false))
}

/// 关闭时把当前窗口状态写盘。最大化时保留最后一次正常尺寸和位置。
fn persist_window_state(window: &WebviewWindow, tracker: &Mutex<WindowState>, path: &Path) {
    let maximized = matches!(window.is_maximized(), Ok(true));
    let scale = safe_scale(window);
    let mut state = lock_state(tracker);
    state.maximized = maximized;
    if !maximized {
        if let Ok(size) = window.inner_size() {
            let logical = size.to_logical::<f64>(scale);
            state.width = logical.width;
            state.height = logical.height;
        }
        if let Ok(position) = window.outer_position() {
            let logical = position.to_logical::<f64>(scale);
            state.x = Some(logical.x);
            state.y = Some(logical.y);
        }
    }
    update_state(tracker, |tracked| *tracked = state);
    save_window_state(path, &state);
}

/// 启动桌面应用。
pub fn run() -> Result<(), Box<dyn Error>> {
    #[cfg(all(target_os = "windows", target_env = "gnu"))]
    webview2_loader::provide(include_bytes!(env!("WEBVIEW2_LOADER_DLL")));
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| start(app.handle()))
        .run(tauri::generate_context!())?;
    Ok(())
}

fn start(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let data = app.path().app_data_dir()?;
    let store = Store::open(data.join("store"))?;
    let dev = tauri::is_dev();

    let listener = std::net::TcpListener::bind(("127.0.0.1", if dev { DEV_API_PORT } else { 0 }))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let assets =
        (!dev).then(|| Arc::new(BundledAssets(app.asset_resolver())) as Arc<dyn WebAssets>);
    let mut state = AppState::new(store, assets, solidcraft()?)?;
    if let Some(exe) = rebon()? {
        let launcher = Arc::new(RebonLauncher { exe });
        let config = ChatConfig::new(launcher, data.join("chat"), format!("http://{addr}"));
        state = state.with_chat(config)?;
    }
    let router = state.router();
    tauri::async_runtime::spawn(async move {
        let served = match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => sop_server::serve(listener, router).await,
            Err(e) => Err(e),
        };
        if let Err(e) = served {
            eprintln!("本机服务已停止：{e}");
        }
    });

    let url = if dev {
        WebviewUrl::App("index.html".into())
    } else {
        WebviewUrl::External(format!("http://{addr}/").parse()?)
    };
    let state_path = data.join(WINDOW_STATE_FILE);
    let saved = load_window_state(&state_path);
    let mut builder = WebviewWindowBuilder::new(app, "main", url)
        .title("SOP Studio")
        .inner_size(saved.width, saved.height)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        // Windows 上默认处理器会拦截 HTML5 拖放事件。
        .disable_drag_drop_handler();
    if let (Some(x), Some(y)) = (saved.x, saved.y) {
        builder = builder.position(x, y);
    }
    if saved.maximized {
        builder = builder.maximized(true);
    }
    let window = builder.build()?;
    let tracker = Arc::new(Mutex::new(saved));
    let event_window = window.clone();
    let event_tracker = Arc::clone(&tracker);
    window.on_window_event(move |event| match event {
        WindowEvent::Resized(size) => {
            match (event_window.is_maximized(), event_window.is_minimized()) {
                (Ok(true), _) => {
                    update_state(&event_tracker, |tracked| tracked.maximized = true);
                }
                (Ok(false), Ok(false)) => {
                    let scale = safe_scale(&event_window);
                    let logical = size.to_logical::<f64>(scale);
                    update_state(&event_tracker, |tracked| {
                        tracked.width = logical.width;
                        tracked.height = logical.height;
                        tracked.maximized = false;
                    });
                }
                _ => {}
            }
        }
        WindowEvent::Moved(position) => {
            if !is_normal(&event_window) {
                return;
            }
            let scale = safe_scale(&event_window);
            let logical = position.to_logical::<f64>(scale);
            update_state(&event_tracker, |tracked| {
                tracked.x = Some(logical.x);
                tracked.y = Some(logical.y);
                tracked.maximized = false;
            });
        }
        WindowEvent::CloseRequested { .. } => {
            persist_window_state(&event_window, &event_tracker, &state_path);
        }
        WindowEvent::Destroyed => {
            let snapshot = lock_state(&event_tracker);
            save_window_state(&state_path, &snapshot);
        }
        _ => {}
    });
    Ok(())
}

/// 程序旁随附的 Rebon；没有时对话接口回 503，界面隐藏对话入口。
fn rebon() -> Result<Option<PathBuf>, Box<dyn Error>> {
    let exe =
        std::env::current_exe()?.with_file_name(format!("rebon{}", std::env::consts::EXE_SUFFIX));
    Ok(exe.is_file().then_some(exe))
}

/// 程序旁随附的 SolidCraft 命令行程序；没有时新建项目只收实例清单。
fn solidcraft() -> Result<Option<PathBuf>, Box<dyn Error>> {
    let exe = std::env::current_exe()?
        .with_file_name(format!("solidcraft-cli{}", std::env::consts::EXE_SUFFIX));
    Ok(exe.is_file().then_some(exe))
}

/// 打包进程序的界面文件。
struct BundledAssets(AssetResolver<Wry>);

impl WebAssets for BundledAssets {
    fn get(&self, path: &str) -> Option<Asset> {
        let asset = self.0.get(path.to_owned())?;
        Some(Asset {
            bytes: asset.bytes,
            mime: asset.mime_type,
        })
    }
}
