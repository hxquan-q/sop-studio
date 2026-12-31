use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sop_ingest::{Occurrence, file_sha256, judge_bom, match_bom, read_bom, read_occurrences};
use sop_model::{ViewerAssembly, ViewerMaterial};
use sop_render::Xf3;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const PIN: &str = include_str!("../../../../../scripts/viewer-engine.json");

#[derive(Deserialize)]
struct Pin {
    name: String,
    version: String,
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
    body_key: String,
}

impl Identity {
    fn check(&self) -> Result<()> {
        let decimal = |s: &str| s.parse::<u64>().is_ok_and(|v| v.to_string() == s);
        let key = self
            .body_key
            .strip_prefix('b')
            .ok_or("显示模型实体键无效")?;
        if key == "0" || !decimal(key) || !self.path_ids.iter().all(|s| decimal(s)) {
            return Err("显示模型实体标识无效".into());
        }
        let payload = serde_json::to_vec(&(&self.path_ids, &self.body_key))?;
        if self.occurrence_path.strip_prefix("/sc/v1/")
            != Some(URL_SAFE_NO_PAD.encode(payload).as_str())
        {
            return Err("实体路径与装配位置或定义键不符".into());
        }
        Ok(())
    }
}
#[derive(Deserialize)]
struct Placed {
    #[serde(flatten)]
    id: Identity,
    world: [[f64; 4]; 4],
}

#[derive(Deserialize)]
struct Scene {
    scene: usize,
    scenes: Vec<Roots>,
    nodes: Vec<Node>,
    meshes: Vec<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Roots {
    nodes: Vec<usize>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(default)]
    children: Vec<usize>,
    matrix: Option<[f64; 16]>,
    rotation: Option<[f64; 4]>,
    scale: Option<[f64; 3]>,
    translation: Option<[f64; 3]>,
    mesh: Option<usize>,
    extras: Option<Identity>,
}

impl Scene {
    fn check_placements(&self, mut expected: HashMap<Identity, Xf3>) -> Result<()> {
        // 只跳过约定的 Z-up 毫米到 Y-up 米的根变换；清单的 world 与其子树同坐标系。
        let root = self.nodes.first().ok_or("显示模型缺少根节点")?;
        let h = std::f64::consts::FRAC_1_SQRT_2;
        if self.scenes.get(self.scene).is_none_or(|s| s.nodes != [0])
            || root.scale != Some([0.001; 3])
            || root.rotation.is_none_or(|q| !close(&q, &[-h, 0.0, 0.0, h]))
            || root.matrix.is_some()
            || root.mesh.is_some()
        {
            return Err("显示模型的根节点或坐标系不符".into());
        }
        let mut seen = vec![false; self.nodes.len()];
        let mut pending = vec![(0, Xf3::IDENTITY)];
        while let Some((index, parent)) = pending.pop() {
            let node = self.nodes.get(index).ok_or("显示模型引用了不存在的节点")?;
            if std::mem::replace(&mut seen[index], true)
                || node.translation.is_some()
                || (index != 0 && (node.rotation.is_some() || node.scale.is_some()))
            {
                return Err("显示模型的层级或变换无效".into());
            }
            let world = node.matrix.map_or(parent, |matrix| {
                let local = Xf3(std::array::from_fn(|i| matrix.as_chunks::<4>().0[i]));
                parent.then(&local)
            });
            if let Some(mesh) = node.mesh {
                let target = node
                    .extras
                    .as_ref()
                    .and_then(|id| expected.remove(id))
                    .ok_or("显示模型有重复或未知的实体标识")?;
                if mesh >= self.meshes.len()
                    || !close(world.0.as_flattened(), target.0.as_flattened())
                {
                    return Err("显示模型的网格或实例位置与实体清单不符".into());
                }
            }
            pending.extend(node.children.iter().map(|&child| (child, world)));
        }
        if !expected.is_empty() || seen.contains(&false) {
            return Err("显示模型缺少装配实体或存在孤立节点".into());
        }
        Ok(())
    }
}

fn close(actual: &[f64], expected: &[f64]) -> bool {
    actual
        .iter()
        .zip(expected)
        .all(|(a, b)| (a - b).abs() <= 1e-8)
}

// GLB 的第一个块是 JSON。逐实体核对标识，不把同一节点的多种材质当成多个零件。
fn check_model(dir: &Path, parts: &[Occurrence]) -> Result<usize> {
    let manifest: sop_render::NativeManifest<Placed> =
        serde_json::from_reader(BufReader::new(File::open(dir.join("manifest.json"))?))?;
    let leaves = manifest.checked_leaves()?;
    let mut file = File::open(dir.join("model.glb"))?;
    let mut header = [0_u8; 20];
    file.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header[8..12].try_into()?);
    let json_size = u32::from_le_bytes(header[12..16].try_into()?);
    if &header[..4] != b"glTF"
        || header[4..8] != 2u32.to_le_bytes()
        || &header[16..] != b"JSON"
        || u64::from(length) != file.metadata()?.len()
        || !json_size.is_multiple_of(4)
        || json_size.saturating_add(28) > length
    {
        return Err("显示文件不完整".into());
    }
    let scene: Scene = serde_json::from_reader(BufReader::new((&mut file).take(json_size.into())))?;
    let mut bin = [0_u8; 8];
    file.read_exact(&mut bin)?;
    let bin_size = u32::from_le_bytes(bin[..4].try_into()?);
    if &bin[4..] != b"BIN\0" || u64::from(json_size) + u64::from(bin_size) + 28 != u64::from(length)
    {
        return Err("显示模型缺少完整的二进制数据".into());
    }
    let count = leaves.len();
    let mut expected = HashMap::with_capacity(count);
    let mut counts = HashMap::new();
    for Placed { id, world } in leaves {
        id.check()?;
        *counts.entry(id.path_ids.join("/")).or_insert(0usize) += 1;
        expected.insert(id, Xf3(world));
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
    scene.check_placements(expected)?;
    Ok(count)
}

fn assembly(dir: &Path) -> Result<(Vec<Occurrence>, usize)> {
    let parts = read_occurrences(&fs::read(dir.join("components.json"))?)?;
    let count = check_model(&dir.join("preview"), &parts)?;
    Ok((parts, count))
}

// 共享网格的索引或二进制内容变化时，实例路径和矩阵可能仍然正确。
fn artifact_digests(dir: &Path) -> Result<[String; 3]> {
    Ok([
        file_sha256(&dir.join("components.json"))?,
        file_sha256(&dir.join("preview/manifest.json"))?,
        file_sha256(&dir.join("preview/model.glb"))?,
    ])
}

fn cached_assembly(dir: &Path) -> Result<(Vec<Occurrence>, usize)> {
    let saved: [String; 3] = serde_json::from_slice(&fs::read(dir.join("digests.json"))?)?;
    if saved != artifact_digests(dir)? {
        return Err("装配缓存内容已变更".into());
    }
    assembly(dir)
}

fn preview_pin() -> Result<Pin> {
    let pin: Pin = serde_json::from_str(PIN)?;
    let release = sop_render::solidcraft_pin()?;
    if pin.name != "solidcraft-cli"
        || pin.version != release.version
        || pin.sha256 != release.sha256
    {
        return Err("查看器与桌面应用的 SolidCraft CLI 版本或摘要不一致".into());
    }
    Ok(pin)
}

fn check_executable(exe: &Path) -> Result<Pin> {
    let pin = preview_pin()?;
    if file_sha256(exe)? != pin.sha256 {
        return Err("SolidCraft 查看器引擎与指定版本的摘要不一致".into());
    }
    sop_render::pinned_solidcraft(exe)?.version()?;
    Ok(pin)
}

impl Engine {
    pub fn open(exe: PathBuf, cache: PathBuf) -> Result<Self> {
        let pin = check_executable(&exe)?;
        let commands = serde_json::to_vec(&pin.commands)?;
        // 清单同时包含版本、可执行文件摘要和命令，合为一层以给 Windows 原子写临时文件留出路径长度。
        let cache = cache.join(sop_store::sha256_hex(PIN.as_bytes()));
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
            match cached_assembly(&target) {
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
            check_executable(&self.exe)?;
            let result = run_preview(&self.exe, work, step)?;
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
            fs::write(
                work.join("digests.json"),
                serde_json::to_vec(&artifact_digests(work)?)?,
            )?;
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

fn run_preview(exe: &Path, work: &Path, step: &Path) -> std::io::Result<std::process::Output> {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.current_dir(work)
        .args(["run", "commands.json", "--in"])
        .arg(step)
        .args(["--results", "--json-out", "components.json", "--quiet"])
        .output()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn release_and_viewer_pin_one_executable() -> Result<()> {
        let pin = preview_pin()?;
        assert_eq!(pin.commands[0]["command"], "component.list");
        assert_eq!(pin.commands[1]["command"], "sop.export_preview");
        Ok(())
    }

    #[test]
    fn occurrence_identity_binds_both_definition_and_placement() -> Result<()> {
        let mut leaf = Identity {
            path_ids: vec!["2".into(), "4".into()],
            body_key: "b1".into(),
            occurrence_path: format!("/sc/v1/{}", URL_SAFE_NO_PAD.encode(br#"[["2","4"],"b1"]"#)),
        };
        leaf.check()?;
        leaf.body_key = "b2".into();
        assert!(leaf.check().is_err());
        leaf.body_key = "b1".into();
        leaf.path_ids[1] = "5".into();
        assert!(leaf.check().is_err());
        Ok(())
    }

    #[test]
    #[ignore = "需要固定版本的 CLI 和公开双实例 STEP"]
    fn native_shared_preview_preserves_two_placement_nodes() -> Result<()> {
        let exe = PathBuf::from(std::env::var_os("SOLIDCRAFT_EXE").ok_or("缺少 SOLIDCRAFT_EXE")?);
        let step =
            PathBuf::from(std::env::var_os("SOP_TEST_CYLINDER_TWICE").ok_or("缺少公开 STEP 样件")?);
        assert_eq!(
            file_sha256(&step)?,
            "ac7c6593181a62d9ba61af0d216c9530b5f9aee12ca2275e4feffcfd3ccd5870"
        );
        sop_render::pinned_solidcraft(&exe)?.version()?;
        let work = tempfile::tempdir()?;
        fs::write(
            work.path().join("commands.json"),
            serde_json::to_vec(&preview_pin()?.commands)?,
        )?;
        let result = run_preview(&exe, work.path(), &step)?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let (parts, count) = assembly(work.path())?;
        assert_eq!(count, 2);
        let preview = work.path().join("preview");
        let glb = preview.join("model.glb");
        let bytes = fs::read(&glb)?;
        let digests = artifact_digests(work.path())?;
        fs::write(
            work.path().join("digests.json"),
            serde_json::to_vec(&digests)?,
        )?;
        assert_eq!(cached_assembly(work.path())?.1, 2);
        let mut modified = bytes.clone();
        let last = modified.last_mut().ok_or("空 GLB")?;
        *last ^= 1;
        fs::write(&glb, modified)?;
        assert!(cached_assembly(work.path()).is_err_and(|e| e.to_string().contains("缓存内容")));
        fs::write(&glb, &bytes)?;
        let size = u32::from_le_bytes(bytes[12..16].try_into()?) as usize;
        let scene: Scene = serde_json::from_slice(&bytes[20..20 + size])?;
        assert_eq!(scene.meshes.len(), 1);
        let paths: HashSet<_> = scene
            .nodes
            .into_iter()
            .filter_map(|n| n.extras)
            .map(|i| i.path_ids.join("/"))
            .collect();
        assert_eq!(paths, HashSet::from(["2/4".to_owned(), "2/5".to_owned()]));
        let path = preview.join("manifest.json");
        let mut manifest: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        // 两处使用同一网格，互换完整身份后路径集合不变，但对应的放置矩阵已错。
        let mut swapped = manifest.clone();
        for field in ["occurrence_path", "path_ids", "body_key"] {
            swapped["leaves"][0][field] = manifest["leaves"][1][field].clone();
            swapped["leaves"][1][field] = manifest["leaves"][0][field].clone();
        }
        fs::write(&path, serde_json::to_vec(&swapped)?)?;
        assert!(check_model(&preview, &parts).is_err_and(|e| e.to_string().contains("实例位置")));
        manifest["leaves"][0]["body_key"] = serde_json::json!("b999");
        fs::write(path, serde_json::to_vec(&manifest)?)?;
        assert!(check_model(&preview, &parts).is_err());
        Ok(())
    }
}
