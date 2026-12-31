//! 署名工程师从查看器保存的原始 JSON 文件导入。

use std::{error::Error, fs::File, io::Read, path::PathBuf};

use clap::{Args, Subcommand};
use sop_model::{Actor, VIEWER_IMPORT_MAX_BYTES};

use super::StoreArg;

#[derive(Subcommand)]
pub(super) enum ViewerCommand {
    /// 整批核对并确认查看器保存的生产 BOM 行
    ImportReview(Input),
    /// 导入查看器保存的装配模块顺序
    ImportBlocks(Input),
}

#[derive(Args)]
pub(super) struct Input {
    #[command(flatten)]
    store: StoreArg,
    project: String,
    /// 查看器保存的 JSON 文件
    file: PathBuf,
    /// 对此次导入负责的工程师署名
    #[arg(long)]
    by: String,
}

pub(super) fn run(command: ViewerCommand) -> Result<(), Box<dyn Error>> {
    let (input, review) = match command {
        ViewerCommand::ImportReview(input) => (input, true),
        ViewerCommand::ImportBlocks(input) => (input, false),
    };
    let mut bytes = Vec::new();
    File::open(&input.file)?
        .take(VIEWER_IMPORT_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > VIEWER_IMPORT_MAX_BYTES {
        return Err("查看器文件超过 16 MiB".into());
    }
    let actor = Actor::Engineer {
        name: Some(input.by),
    };
    let mut store = input.store.open_existing()?;
    let output = if review {
        let file = serde_json::from_slice(&bytes)?;
        serde_json::to_string_pretty(&store.import_viewer_reviews(
            &input.project,
            &actor,
            &file,
        )?)?
    } else {
        let book = serde_json::from_slice(&bytes)?;
        serde_json::to_string_pretty(&store.import_viewer_blocks(&input.project, &actor, &book)?)?
    };
    println!("{output}");
    Ok(())
}
