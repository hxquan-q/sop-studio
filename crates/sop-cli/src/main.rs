//! `sop` 命令行：抽取版式模板、独立复审文件，以及对本机存储新建项目、导入、按 BOM 查件出图、
//! 生成、回收、署名和启动服务。

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
#[cfg(feature = "engineer")]
use std::sync::Arc;

mod bom;
#[cfg(feature = "engineer")]
mod viewer_import;

#[cfg(feature = "engineer")]
use clap::ValueEnum;
use clap::{Parser, Subcommand};
use sop_ingest::{Alias, ProjectMeta, SolidCraftStep, import_project};
#[cfg(feature = "engineer")]
use sop_model::SignRole;
use sop_model::{AuditResult, CompanyLibrary, FileChange, Page, Severity, Verdict};
#[cfg(feature = "engineer")]
use sop_server::{AppState, ChatConfig, DirAssets, RebonLauncher, WebAssets};
use sop_store::{SourceFile, Store};
use sop_writer::{SourceBook, extract_template};

#[derive(Parser)]
#[command(name = "sop", version, about = "SOP Studio 命令行")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 版式模板
    Template {
        #[command(subcommand)]
        command: TemplateCommand,
    },
    /// 不经存储，直接拿配方复审一个工作簿；有拦截项时退出码为 1
    Audit {
        /// 公司库 library.json
        #[arg(long)]
        library: PathBuf,
        /// 存放工序页 *.json 的目录
        #[arg(long)]
        pages: PathBuf,
        /// 要复审的工作簿
        file: PathBuf,
    },
    /// 由工艺路线、BOM 和整机 STEP（或已读出的实例清单）新建项目
    New {
        #[command(flatten)]
        store: StoreArg,
        /// 项目编号
        #[arg(long)]
        id: String,
        /// 产品名称
        #[arg(long)]
        name: String,
        /// 产品型号
        #[arg(long)]
        model: String,
        /// 产品版本
        #[arg(long)]
        revision: String,
        /// 工艺路线（CSV 或工作簿）
        #[arg(long)]
        route: PathBuf,
        /// BOM 工作簿
        #[arg(long)]
        bom: PathBuf,
        /// CAD 名称或图号到 BOM 料号的别名表 JSON
        #[arg(long)]
        aliases: Option<PathBuf>,
        /// 整机 STEP，经 --solidcraft 读出装配实例
        #[arg(long, requires = "solidcraft", required_unless_present = "assembly")]
        step: Option<PathBuf>,
        /// SolidCraft 命令行程序
        #[arg(long)]
        solidcraft: Option<PathBuf>,
        /// 已由 SolidCraft 读出的实例清单 JSON，代替 --step
        #[arg(long, conflicts_with = "step")]
        assembly: Option<PathBuf>,
        /// 新页面用的版式编号；公司库只有一个版式时可省略
        #[arg(long)]
        layout: Option<String>,
    },
    /// 从导出目录导入公司库、项目、工序页、配图和已有修订
    Import {
        #[command(flatten)]
        store: StoreArg,
        /// 导出目录
        dir: PathBuf,
        /// 项目已存在且内容不同时，以导入内容替换
        #[arg(long)]
        replace: bool,
    },
    /// 列出存储里的项目
    Projects {
        #[command(flatten)]
        store: StoreArg,
    },
    /// 按 BOM 行在图纸里找零件和出图
    Bom {
        #[command(subcommand)]
        command: bom::BomCommand,
    },
    /// 工程师从独立查看器导入核对记录或模块顺序
    #[cfg(feature = "engineer")]
    Viewer {
        #[command(subcommand)]
        command: viewer_import::ViewerCommand,
    },
    /// 按当前配方生成工作簿修订并复审
    Generate {
        #[command(flatten)]
        store: StoreArg,
        project: String,
    },
    /// 收回在 Excel 里改过的工作簿，存为新修订并复审
    Upload {
        #[command(flatten)]
        store: StoreArg,
        project: String,
        file: PathBuf,
    },
    /// 列出各修订的复审结论和签核门禁
    Review {
        #[command(flatten)]
        store: StoreArg,
        project: String,
    },
    /// 以某个角色署名最新修订；须给出该修订文件的 SHA-256
    #[cfg(feature = "engineer")]
    Sign {
        #[command(flatten)]
        store: StoreArg,
        project: String,
        revision: u32,
        #[arg(long)]
        sha256: String,
        #[arg(long)]
        name: String,
        #[arg(long, value_enum)]
        role: Role,
    },
    /// 启动本机服务，界面和 /api 在同一端口
    #[cfg(feature = "engineer")]
    Serve {
        #[command(flatten)]
        store: StoreArg,
        /// 监听端口，只绑定 127.0.0.1
        #[arg(long, default_value_t = 5180)]
        port: u16,
        /// 前端构建目录，例如 apps/web/dist；不给则只提供 /api
        #[arg(long)]
        web: Option<PathBuf>,
        /// 已验证的 rebon.exe；与 --chat 同时给出启用对话
        #[arg(long)]
        rebon: Option<PathBuf>,
        /// 对话 Agent 的档案根目录：模型服务设置 chat-settings.json 和各对话的 Agent 档案
        #[arg(long, requires = "rebon")]
        chat: Option<PathBuf>,
        /// SolidCraft 命令行程序；给出后新建项目可直接上传 STEP
        #[arg(long)]
        solidcraft: Option<PathBuf>,
    },
}

#[derive(clap::Args)]
struct StoreArg {
    /// 本机存储目录（studio.sqlite 和不可变文件所在处）
    #[arg(long = "store")]
    path: PathBuf,
}

impl StoreArg {
    fn open(&self) -> Result<Store, Box<dyn Error>> {
        Ok(Store::open(&self.path)?)
    }

    /// 只读命令用：路径写错时报错，不新建空存储。
    fn open_existing(&self) -> Result<Store, Box<dyn Error>> {
        if !self.path.join("studio.sqlite").is_file() {
            return Err(format!("{} 不是 SOP Studio 的存储目录", self.path.display()).into());
        }
        self.open()
    }
}

#[cfg(feature = "engineer")]
#[derive(Clone, Copy, ValueEnum)]
enum Role {
    Drafter,
    Reviewer,
    Rechecker,
    Approver,
}

#[cfg(feature = "engineer")]
impl From<Role> for SignRole {
    fn from(role: Role) -> Self {
        match role {
            Role::Drafter => SignRole::Drafter,
            Role::Reviewer => SignRole::Reviewer,
            Role::Rechecker => SignRole::Rechecker,
            Role::Approver => SignRole::Approver,
        }
    }
}

#[derive(Subcommand)]
enum TemplateCommand {
    /// 从一本受控 SOP 的某张工序表抽出空白版式模板
    Extract {
        /// 受控 SOP 工作簿
        #[arg(long)]
        source: PathBuf,
        /// 作为模板的工序表名
        #[arg(long)]
        sheet: String,
        /// 公司库 library.json
        #[arg(long)]
        library: PathBuf,
        /// 版式 ID
        #[arg(long)]
        layout: String,
        /// 输出的模板文件
        #[arg(long)]
        out: PathBuf,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("错误：{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode, Box<dyn Error>> {
    match cli.command {
        Command::Template {
            command:
                TemplateCommand::Extract {
                    source,
                    sheet,
                    library,
                    layout,
                    out,
                },
        } => {
            let library: CompanyLibrary = read_json(&library)?;
            let layout = library
                .layouts
                .iter()
                .find(|l| l.id == layout)
                .ok_or_else(|| format!("公司库里没有版式 {layout}"))?;
            let book = SourceBook::open(&fs::read(&source)?)?;
            let template = extract_template(&book, &sheet, layout)?;
            let bytes = template.to_package("模板", layout)?.to_bytes()?;
            if let Some(dir) = out.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(&out, bytes)?;
            println!("已写出模板 {}", out.display());
        }
        Command::Audit {
            library,
            pages,
            file,
        } => {
            let library: CompanyLibrary = read_json(&library)?;
            let pages = read_pages(&pages)?;
            let result = sop_audit::audit(&library, &pages, 0, &fs::read(&file)?)?;
            print_audit(&result);
            return Ok(if result.verdict == Verdict::Pass {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        Command::New {
            store,
            id,
            name,
            model,
            revision,
            route,
            bom,
            aliases,
            step,
            solidcraft,
            assembly,
            layout,
        } => {
            let mut store = store.open()?;
            let geometry = step
                .as_deref()
                .or(assembly.as_deref())
                .ok_or("须给出 --step 或 --assembly")?;
            let mut files = [route.as_path(), bom.as_path(), geometry];
            let names = files
                .map(file_name)
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?;
            store.check_new_project(&id, &names, layout.as_deref())?;
            let aliases: Vec<Alias> = match aliases {
                Some(path) => read_json(&path)?,
                None => Vec::new(),
            };
            // 引擎读取和归档使用同一份内容，项目记录保留原文件名。
            let snapshot;
            let assembly_json = match (step.as_deref(), solidcraft) {
                (Some(source), Some(exe)) => {
                    snapshot = SolidCraftStep::snapshot(source)?;
                    files[2] = snapshot.as_path();
                    eprintln!("正在读取 STEP 装配，整机可能需要十几分钟……");
                    sop_server::pinned_solidcraft(exe)?
                        .assembly(files[2], &store.solidcraft_cache())?
                }
                (None, _) => fs::read(geometry)?,
                _ => return Err("读取 STEP 需要指定 --solidcraft".into()),
            };
            let meta = ProjectMeta {
                id: id.clone(),
                name,
                model,
                revision,
            };
            let draft = import_project(meta, &route, &bom, &assembly_json, &aliases)?;
            let sources: Vec<SourceFile> = names
                .iter()
                .zip(files)
                .map(|(name, path)| SourceFile { name, path })
                .collect();
            let step_index = step.is_some().then_some(sources.len() - 1);
            let project = store.create_project(draft, &sources, step_index, layout.as_deref())?;
            let record = store.ingest_record(&id)?;
            let pending = project
                .route
                .iter()
                .filter(|op| matches!(op.state, sop_model::WorkState::NeedsConfirmation { .. }))
                .count();
            println!(
                "已新建项目 {id}：{} 道工序（{pending} 道待确认），BOM {} 行，装配实例未匹配 {} 个，发现 {} 项",
                project.route.len(),
                record.bom.len(),
                record.matches.unmatched_occurrences.len(),
                record.findings.len()
            );
        }
        Command::Import {
            store,
            dir,
            replace,
        } => {
            let report = store.open()?.import(&dir, replace)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Projects { store } => {
            for project in store.open_existing()?.projects()? {
                println!("{}  {}", project.id, project.name);
            }
        }
        Command::Bom { command } => return bom::run(command),
        #[cfg(feature = "engineer")]
        Command::Viewer { command } => viewer_import::run(command)?,
        Command::Generate { store, project } => {
            let mut store = store.open()?;
            let revision = store.generate(&project)?;
            if let Some(reason) = &revision.output_skipped {
                eprintln!("修订没有复制进项目文件夹：{reason}");
            }
            print_gate(&store, &project, revision.number)?;
        }
        Command::Upload {
            store,
            project,
            file,
        } => {
            let name = file
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("文件名无法识别")?
                .to_owned();
            let mut store = store.open()?;
            let revision = store.upload(&project, &name, &fs::read(&file)?)?;
            print_gate(&store, &project, revision.number)?;
        }
        Command::Review { store, project } => {
            let state = store.open()?.review_state(&project)?;
            for revision in &state.history.revisions {
                let gate = state
                    .gates
                    .iter()
                    .find(|g| g.revision == revision.number)
                    .map(|g| format!("{:?}", g.gate))
                    .unwrap_or_default();
                println!(
                    "修订 {}  {}  {}  门禁 {gate}",
                    revision.number, revision.created_at, revision.file.sha256
                );
            }
            for audit in &state.history.audits {
                print_audit(audit);
            }
        }
        #[cfg(feature = "engineer")]
        Command::Sign {
            store,
            project,
            revision,
            sha256,
            name,
            role,
        } => {
            let signature = store
                .open()?
                .sign(&project, revision, &sha256, &name, role.into())?;
            println!("{}", serde_json::to_string_pretty(&signature)?);
        }
        #[cfg(feature = "engineer")]
        Command::Serve {
            store,
            port,
            web,
            rebon,
            chat,
            solidcraft,
        } => {
            if let Some(exe) = &solidcraft {
                sop_server::pinned_solidcraft(exe)?.version()?;
            }
            let store = store.open()?;
            let assets = web.map(|dir| Arc::new(DirAssets(dir)) as Arc<dyn WebAssets>);
            let mut state = AppState::new(store, assets, solidcraft)?;
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
                let addr = listener.local_addr()?;
                if let (Some(exe), Some(root)) = (rebon, chat) {
                    let launcher = Arc::new(RebonLauncher { exe });
                    let config = ChatConfig::new(launcher, root, format!("http://{addr}"));
                    state = state.with_chat(config)?;
                }
                println!("SOP Studio 已启动：http://{addr}/");
                sop_server::serve(listener, state.router()).await?;
                Ok::<(), Box<dyn Error>>(())
            })?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn file_name(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("无法识别文件名：{}", path.display()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, Box<dyn Error>> {
    let text = fs::read_to_string(path).map_err(|e| format!("读 {} 失败：{e}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|e| format!("{} 不是有效的 JSON：{e}", path.display()).into())
}

fn read_pages(dir: &Path) -> Result<Vec<Page>, Box<dyn Error>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    paths.iter().map(|p| read_json(p)).collect()
}

fn print_gate(store: &Store, project: &str, number: u32) -> Result<(), Box<dyn Error>> {
    let revision = store.revision(project, number)?;
    let gate = store.gate(project, number)?;
    println!(
        "修订 {}  {}  门禁 {:?}",
        revision.number, revision.file.sha256, gate.gate
    );
    for change in &gate.unchecked {
        let line = match change {
            FileChange::Field {
                page_id,
                field,
                before,
                after,
                ..
            } => format!("{page_id} {field:?}：「{before}」改为「{after}」，复审未覆盖"),
            FileChange::FileOnly {
                page_id,
                description,
            } => format!("{} {description}", page_id.as_deref().unwrap_or("-")),
        };
        println!("  [待确认] {line}");
    }
    let history = store.review(project)?;
    if let Some(audit) = history.audits.iter().find(|a| a.revision == number) {
        print_audit(audit);
    }
    Ok(())
}

fn print_audit(result: &AuditResult) {
    println!("复审修订 {}：{:?}", result.revision, result.verdict);
    for finding in &result.findings {
        let level = match finding.severity {
            Severity::Blocking => "拦截",
            Severity::Review => "待看",
        };
        let page = finding.page_id.as_deref().unwrap_or("-");
        let detail = match (&finding.expected, &finding.actual) {
            (Some(e), Some(a)) => format!("（应为 {e}，文件为 {a}）"),
            (Some(e), None) => format!("（应为 {e}）"),
            (None, Some(a)) => format!("（文件为 {a}）"),
            (None, None) => String::new(),
        };
        println!("  [{level}] {page} {}{detail}", finding.message);
    }
}
