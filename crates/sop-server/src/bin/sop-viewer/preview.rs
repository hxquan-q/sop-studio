use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use sop_ingest::{Occurrence, file_sha256, judge_bom, match_bom, read_bom, read_occurrences};
use sop_model::{ViewerAssembly, ViewerMaterial};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const PIN: &str = include_str!("../../../../../scripts/viewer-engine.json");

#[derive(Deserialize)]
struct Pin {
    sha256: String,
    commands: serde_json::Value,
}

pub struct Engine {
    exe: PathBuf,
    pub cache: PathBuf,
    commands: Vec<u8>,
}

#[derive(Deserialize, PartialEq, Eq, Hash)]
struct Identity {
    occurrence_path: String,
    path_ids: Vec<String>,
}
#[derive(Deserialize)]
struct Manifest {
    leaves: Vec<Identity>,
    warnings: Vec<String>,
}
#[derive(Deserialize)]
struct Scene {
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    mesh: Option<usize>,
    extras: Option<Identity>,
}

// GLB 的第一个块是 JSON。逐实体核对标识，不把同一节点的多种材质当成多个零件。
fn check_model(dir: &Path, parts: &[Occurrence]) -> Result<usize> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(dir.join("manifest.json"))?)?;
    if !manifest.warnings.is_empty() {
        return Err(manifest.warnings.join("\n").into());
    }
    let mut file = File::open(dir.join("model.glb"))?;
    let mut header = [0_u8; 20];
    file.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header[8..12].try_into()?);
    let json_size = u32::from_le_bytes(header[12..16].try_into()?);
    if &header[..4] != b"glTF"
        || &header[16..] != b"JSON"
        || u64::from(length) != file.metadata()?.len()
        || json_size > length
    {
        return Err("显示文件不完整".into());
    }
    let scene: Scene = serde_json::from_reader(BufReader::new(file.take(json_size.into())))?;
    let count = manifest.leaves.len();
    let mut expected: HashSet<_> = manifest.leaves.into_iter().collect();
    let mut counts = HashMap::new();
    for id in &expected {
        *counts.entry(id.path_ids.join("/")).or_insert(0usize) += 1;
    }
    if count == 0
        || expected.len() != count
        || parts
            .iter()
            .any(|p| counts.remove(&p.occurrence_id).unwrap_or(0) != p.bodies.len())
        || !counts.is_empty()
    {
        return Err("装配清单与实体标识不一致".into());
    }
    for node in scene.nodes.into_iter().filter(|node| node.mesh.is_some()) {
        if !node.extras.is_some_and(|id| expected.remove(&id)) {
            return Err("显示模型有重复或未知的实体标识".into());
        }
    }
    if !expected.is_empty() {
        return Err("显示模型缺少装配实体".into());
    }
    Ok(count)
}

fn assembly(dir: &Path) -> Result<(Vec<Occurrence>, usize)> {
    let parts = read_occurrences(&fs::read(dir.join("components.json"))?)?;
    let count = check_model(&dir.join("preview"), &parts)?;
    Ok((parts, count))
}

impl Engine {
    pub fn open(exe: PathBuf, cache: PathBuf) -> Result<Self> {
        let pin: Pin = serde_json::from_str(PIN)?;
        if file_sha256(&exe)? != pin.sha256 {
            return Err("SolidCraft 查看器引擎与指定版本的摘要不一致".into());
        }
        let commands = serde_json::to_vec(&pin.commands)?;
        let dir = cache.join(pin.sha256);
        fs::create_dir_all(&dir)?;
        let mut recipe = tempfile::NamedTempFile::new_in(&dir)?;
        std::io::Write::write_all(&mut recipe, &commands)?;
        let cache = dir.join(file_sha256(recipe.path())?);
        fs::create_dir_all(&cache)?;
        Ok(Self {
            exe,
            cache,
            commands,
        })
    }

    pub fn import(&self, step: &Path, bom: &Path) -> Result<ViewerAssembly> {
        let lines = read_bom(bom)
            .map_err(|e| {
                format!(
                    "生产物料清单读取失败，需含同名工作表。{}",
                    e.to_string().replace(&*bom.to_string_lossy(), "BOM")
                )
            })?
            .lines;
        let key = file_sha256(step)?;
        let target = self.cache.join(&key);
        let cached = if target.is_dir() {
            match assembly(&target) {
                Ok(valid) => Some(valid),
                Err(error) => {
                    eprintln!("模型缓存未通过校验，重新导入：{error}");
                    let stale = tempfile::tempdir_in(&self.cache)?;
                    fs::rename(&target, stale.path().join("invalid"))?;
                    None
                }
            }
        } else {
            None
        };
        let (parts, body_count) = if let Some(valid) = cached {
            valid
        } else {
            let attempt = tempfile::tempdir_in(&self.cache)?;
            let work = attempt.path();
            fs::write(work.join("commands.json"), &self.commands)?;
            let result = Command::new(&self.exe)
                .current_dir(work)
                .args(["run", "commands.json", "--in"])
                .arg(step)
                .args(["--results", "--json-out", "components.json", "--quiet"])
                .output()?;
            if !result.status.success() {
                return Err(format!(
                    "SolidCraft 导入失败（{}）{}",
                    result.status,
                    String::from_utf8_lossy(&result.stderr)
                        .replace(&*step.to_string_lossy(), "STEP")
                        .replace(&*work.to_string_lossy(), "工作目录")
                )
                .into());
            }
            let parsed = assembly(work)?;
            compact(&work.join("preview/model.glb"))?;
            check_model(&work.join("preview"), &parsed.0)?;
            fs::rename(work, &target)?;
            parsed
        };
        let (report, _) = match_bom(&lines, &parts, &[]);
        let rows = judge_bom(&lines, &report, &[], &[])
            .into_iter()
            .zip(lines)
            .map(|(judge, line)| ViewerMaterial {
                bom_row: line.row,
                sequence: line.sequence,
                parent_sequence: line.parent_sequence,
                part_no: line.part_no,
                drawing_no: line.drawing_no,
                name: line.name,
                specification: line.specification,
                qty_product: line.qty_product,
                state: judge.state,
                candidates: judge.candidates,
                differences: judge.differences,
            })
            .collect();
        Ok(ViewerAssembly {
            model: format!("/model/{key}"),
            body_count,
            rows,
        })
    }
}

// 旧版 fork 会为每次放置重复写出顶点和索引。仅合并字节完全一致的缓冲区，
// 保留每个节点的路径、变换和各图元的材质。
fn compact(path: &Path) -> Result<()> {
    let file = fs::read(path)?;
    let n = u32::from_le_bytes(file[12..16].try_into()?) as usize;
    let mut data: serde_json::Value = serde_json::from_slice(&file[20..20 + n])?;
    let source = file.get(28 + n..).ok_or("GLB 缺少二进制块")?;
    let mut bytes = Vec::new();
    let mut offsets = HashMap::new();
    let mut views = Vec::new();
    let mut by_view = HashMap::new();
    let mut indices = Vec::new();
    for view in data["bufferViews"].as_array_mut().ok_or("缺少显示缓冲区")? {
        let offset = view["byteOffset"].as_u64().unwrap_or(0) as usize;
        let size = view["byteLength"].as_u64().ok_or("缺少缓冲区长度")? as usize;
        let block = source
            .get(offset..offset.saturating_add(size))
            .ok_or("显示缓冲区越界")?;
        let start = offsets.entry(block).or_insert_with(|| {
            let start = bytes.len();
            bytes.extend_from_slice(block);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            start
        });
        view["byteOffset"] = (*start).into();
        indices.push(*by_view.entry(view.clone()).or_insert_with(|| {
            views.push(view.clone());
            views.len() - 1
        }));
    }
    for accessor in data["accessors"].as_array_mut().ok_or("缺少显示数据索引")? {
        let index = accessor["bufferView"].as_u64().ok_or("显示数据索引无效")? as usize;
        accessor["bufferView"] = (*indices.get(index).ok_or("显示数据索引越界")?).into();
    }
    data["bufferViews"] = views.into();
    data["buffers"][0]["byteLength"] = bytes.len().into();
    let mut json = serde_json::to_vec(&data)?;
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut out = file[..12].to_vec();
    out[8..12].copy_from_slice(&u32::try_from(28 + json.len() + bytes.len())?.to_le_bytes());
    for (kind, chunk) in [(b"JSON", &json), (b"BIN\0", &bytes)] {
        out.extend_from_slice(&u32::try_from(chunk.len())?.to_le_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(chunk);
    }
    fs::write(path, out)?;
    Ok(())
}
