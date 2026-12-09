//! SOP Studio 桌面外壳：在本机起 `/api` 服务，窗口加载 `apps/web` 的界面。
//!
//! 开发时界面来自 `devUrl`，服务固定在 5180 端口，由 vite 把 `/api` 转发过来；
//! 打包后服务绑定随机端口，界面文件从程序内嵌资源读出，窗口直接打开该地址。
//! 数据放在系统应用数据目录下的 `store`。程序旁随附 SolidCraft 时，新建项目可直接上传 STEP；
//! 随附 Rebon 时启用对话 Agent，模型服务设置和各对话的 Agent 档案放在 `chat`。

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;

use sop_server::{AppState, Asset, ChatConfig, RebonLauncher, WebAssets};
use sop_store::Store;
use tauri::{AppHandle, AssetResolver, Manager, WebviewUrl, WebviewWindowBuilder, Wry};

const DEV_API_PORT: u16 = 5180;

/// 启动桌面应用。
pub fn run() -> Result<(), Box<dyn Error>> {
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
    WebviewWindowBuilder::new(app, "main", url)
        .title("SOP Studio")
        .inner_size(1440.0, 900.0)
        .min_inner_size(1024.0, 680.0)
        // Windows 上默认处理器会拦截 HTML5 拖放事件。
        .disable_drag_drop_handler()
        .build()?;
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
