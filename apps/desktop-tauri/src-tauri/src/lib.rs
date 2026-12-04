//! SOP Studio 桌面外壳：在本机起 `/api` 服务，窗口加载 `apps/web` 的界面。
//!
//! 开发时界面来自 `devUrl`，服务固定在 5180 端口，由 vite 把 `/api` 转发过来；
//! 打包后服务绑定随机端口，界面文件从程序内嵌资源读出，窗口直接打开该地址。
//! 数据放在系统应用数据目录下的 `store`。程序旁随附 SolidCraft 时，新建项目可直接上传 STEP；
//! 随附 Rebon 时启用对话 Agent，模型服务设置和各对话的 Agent 档案放在 `chat`。

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sop_server::{AgentConfig, AppState, Asset, ChatConfig, RebonLauncher, WebAssets};
use sop_store::Store;
use tauri::{AppHandle, AssetResolver, Manager, WebviewUrl, WebviewWindowBuilder, Wry};

/// Agent 调用只读查询服务时，在事实文件路径前传的子命令。
pub const LOOKUP_ARG: &str = "mcp-lookup";

const DEV_API_PORT: u16 = 5180;
const AGENT_TIMEOUT: Duration = Duration::from_secs(180);

/// 启动桌面应用。
pub fn run() -> Result<(), Box<dyn Error>> {
    tauri::Builder::default()
        .setup(|app| start(app.handle()))
        .run(tauri::generate_context!())?;
    Ok(())
}

/// 作为 Agent 的只读查询服务运行（MCP，经标准输入输出）。
pub fn lookup(facts: &Path) -> Result<(), Box<dyn Error>> {
    sop_agent::serve_lookup(facts, std::io::stdin().lock(), std::io::stdout().lock())?;
    Ok(())
}

fn start(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let data = app.path().app_data_dir()?;
    let store = Store::open(data.join("store"))?;
    let agent = agent_config(&data)?;
    let dev = tauri::is_dev();

    let listener = std::net::TcpListener::bind(("127.0.0.1", if dev { DEV_API_PORT } else { 0 }))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let assets =
        (!dev).then(|| Arc::new(BundledAssets(app.asset_resolver())) as Arc<dyn WebAssets>);
    let mut state = AppState::new(store, assets, agent, solidcraft()?)?;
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
        .build()?;
    Ok(())
}

/// Agent 只在两样都齐时启用：程序旁随附的 Rebon，以及数据目录下
/// `agent/rebon-config/config.json` 里配置的模型提供方。缺任一样，界面隐藏提问入口。
fn agent_config(data: &Path) -> Result<Option<Arc<AgentConfig>>, Box<dyn Error>> {
    let exe = std::env::current_exe()?;
    let Some(rebon_exe) = rebon()? else {
        return Ok(None);
    };
    let profile_dir = data.join("agent");
    if !profile_dir
        .join("rebon-config")
        .join("config.json")
        .is_file()
    {
        return Ok(None);
    }
    Ok(Some(Arc::new(AgentConfig {
        rebon_exe,
        profile_dir,
        lookup_command: exe,
        lookup_args: vec![LOOKUP_ARG.to_owned()],
        timeout: AGENT_TIMEOUT,
    })))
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
