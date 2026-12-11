//! 文件夹项目：一个项目就是磁盘上的一个文件夹。工程师的原件放在里面，Studio 生成的修订
//! 也复制一份进去；Studio 自己的数据仍在存储里。

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};
use sop_model::{Actor, FileRole, Project, ProjectPatch, Revision, StoredFile};
use tempfile::{NamedTempFile, TempPath};

use crate::create::{product_label, source_path};
use crate::error::{Result, StoreError, io_at};
use crate::store::{Store, folder_key, from_json, safe_rel, save_page, save_project, to_json};

/// Studio 写出修订工作簿的子文件夹。
pub const OUTPUT_DIR: &str = "输出";

/// 读文件夹状态时要的存储内容。持存储锁时取出，扫描文件夹时不再占用存储。
#[derive(Debug, Clone)]
pub struct FolderSnapshot {
    pub project: Project,
    pub folder: PathBuf,
    pub imported: bool,
    /// 指认过用处的文件：相对路径和用处。
    pub assigned: Vec<(String, FileRole)>,
    /// 有内容凭证的指认按相对路径核验；老指认由存储限制在原绑定目录。
    pub role_fingerprints: BTreeMap<String, String>,
    /// 当前导入里从文件夹来的原件：在文件夹里的相对路径和归档记录。
    pub sources: Vec<(String, StoredFile)>,
    /// 本项目各修订文件的摘要。
    pub revisions: Vec<String>,
}

/// 要放进项目文件夹的一份文件：在文件夹里的相对路径（以 `/` 分隔）和现在的位置。
#[derive(Debug, Clone)]
pub struct Incoming {
    pub rel: String,
    pub path: PathBuf,
}

impl Store {
    /// 打开一个文件夹项目。已有项目绑定这个文件夹就返回它；否则文件夹不存在时新建，
    /// 再建一个空项目：编号取 `p1`、`p2`……中没用过的，名称取文件夹名，型号和版本留空。
    /// 盘符根目录和 Studio 自己的数据目录（含其中的子文件夹）不能做项目文件夹。
    pub fn open_folder(&mut self, path: &str) -> Result<Project> {
        let folder = folder_path(path)?;
        self.check_folder(&folder)?;
        if let Some(id) = self.folder_owner(&folder, None)? {
            return self.project(&id);
        }
        fs::create_dir_all(&folder).map_err(io_at(Path::new(&folder)))?;
        let id = self.free_project_id()?;
        let name = Path::new(&folder)
            .file_name()
            .map_or_else(|| folder.clone(), |n| n.to_string_lossy().into_owned());
        let project = Project {
            id,
            name,
            model: String::new(),
            revision: String::new(),
            route: Vec::new(),
            book: Vec::new(),
            views: Vec::new(),
            datums: Vec::new(),
            substitutions: Vec::new(),
            folder: Some(folder),
        };
        self.put_project(&project, &[])?;
        Ok(project)
    }

    fn check_folder(&self, folder: &str) -> Result<()> {
        let path = Path::new(folder);
        if path.parent().is_none() {
            return Err(StoreError::Invalid(format!(
                "{folder} 是盘符根目录，不能做项目文件夹"
            )));
        }
        let store = normalized(&self.root)?;
        let key = |p: &Path| PathBuf::from(folder_key(&p.to_string_lossy()));
        if key(path).starts_with(key(&store)) {
            return Err(StoreError::Invalid(format!(
                "{folder} 在 Studio 的数据目录里，不能做项目文件夹"
            )));
        }
        Ok(())
    }

    /// 绑定这个文件夹的项目编号；不新建。
    pub fn folder_project(&self, path: &str) -> Result<Option<String>> {
        self.folder_owner(&folder_path(path)?, None)
    }

    fn folder_owner(&self, folder: &str, except: Option<&str>) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT id FROM projects WHERE folder = ?1 AND id IS NOT ?2",
                params![folder_key(folder), except],
                |r| r.get(0),
            )
            .optional()?)
    }

    fn free_project_id(&self) -> Result<String> {
        for n in 1u32.. {
            let id = format!("p{n}");
            match self.project(&id) {
                Err(StoreError::NotFound(_)) if !self.project_dir(&id)?.exists() => return Ok(id),
                Err(StoreError::NotFound(_)) | Ok(_) => {}
                Err(e) => return Err(e),
            }
        }
        Err(StoreError::Invalid("没有可用的项目编号".into()))
    }

    /// 改项目的名称、型号、版本或文件夹。名称或型号变了时，各工序页页眉的产品栏跟着改，
    /// 按普通保存页面写入，页面版本加一，写入者记为 `by`（对话里的改动带上轮次 `turn`）；
    /// 已有工序页时这种改动只接受工程师，或照工程师答复改（见 [`Self::update_project_meta_as_answered`]）。
    /// 新文件夹要存在，且不能是别的项目的文件夹，也不能是盘符根目录或 Studio 的数据目录。
    pub fn update_project_meta(
        &mut self,
        id: &str,
        turn: Option<&str>,
        by: &Actor,
        patch: ProjectPatch,
    ) -> Result<Project> {
        self.patch_project(id, turn, by, patch, false)
    }

    /// Agent 照工程师在本轮对话里对 `question_id` 的答复改名称、型号或版本：给出的每个值都要
    /// 逐字出现在答复里。值出自工程师，已有工序页时也照改页眉。
    pub fn update_project_meta_as_answered(
        &mut self,
        id: &str,
        turn: &str,
        by: &Actor,
        patch: ProjectPatch,
        question_id: &str,
    ) -> Result<Project> {
        let cid = self.turn(turn)?.conversation_id;
        if self.conversation(&cid)?.project_id.as_deref() != Some(id) {
            return Err(StoreError::Invalid(format!("对话 {cid} 没有归到项目 {id}")));
        }
        let (prompt, answer) = self.question_answer(&cid, question_id)?;
        let answer = answer.ok_or_else(|| crate::chat::no_answer(question_id))?;
        let prompt = prompt.unwrap_or_default();
        if patch.folder.is_some() {
            return Err(StoreError::Invalid("项目文件夹不按答复改".into()));
        }
        for (what, words, value) in [
            ("名称", &["名称", "项目名", "名字"][..], &patch.name),
            ("型号", &["型号"][..], &patch.model),
            ("版本", &["版本"][..], &patch.revision),
        ] {
            let Some(value) = value.as_deref().map(str::trim) else {
                continue;
            };
            if !words.iter().any(|w| prompt.contains(w)) {
                return Err(StoreError::Invalid(format!(
                    "{question_id} 没有问{what}，不能按它的答复改{what}"
                )));
            }
            if !states_value(&answer, value) {
                return Err(StoreError::Invalid(format!(
                    "{what}「{value}」不是工程师对 {question_id} 的答复「{answer}」里单独写出的值：\
                     照抄答复里用引号括起或用标点隔开的那一段"
                )));
            }
        }
        self.patch_project(id, Some(turn), by, patch, true)
    }

    fn patch_project(
        &mut self,
        id: &str,
        turn: Option<&str>,
        by: &Actor,
        patch: ProjectPatch,
        answered: bool,
    ) -> Result<Project> {
        let mut project = self.project(id)?;
        let before = product_label(&project);
        let named = (project.name.clone(), project.model.clone());
        if let Some(name) = patch.name {
            let name = name.trim();
            if name.is_empty() {
                return Err(StoreError::Invalid("项目名称不能为空".into()));
            }
            project.name = name.to_owned();
        }
        if let Some(model) = patch.model {
            project.model = model.trim().to_owned();
        }
        if let Some(revision) = patch.revision {
            project.revision = revision.trim().to_owned();
        }
        if let Some(folder) = patch.folder {
            let folder = folder_path(&folder)?;
            self.check_folder(&folder)?;
            if !Path::new(&folder).is_dir() {
                return Err(StoreError::NotFound(format!("文件夹 {folder}")));
            }
            if let Some(other) = self.folder_owner(&folder, Some(id))? {
                return Err(StoreError::Conflict(format!(
                    "文件夹 {folder} 已是项目 {other} 的文件夹"
                )));
            }
            project.folder = Some(folder);
        }
        // 改页眉不是 Agent 草稿，署名前查不出来：有工序页以后，名称和型号只用工程师给的值。
        // 按字段比，拼成的页眉碰巧不变的改法也拦下。
        if (project.name != named.0 || project.model != named.1)
            && !answered
            && !matches!(by, Actor::Engineer { .. })
            && !self.pages(id)?.is_empty()
        {
            return Err(StoreError::Conflict(
                "项目已有工序页，名称和型号会改到每页页眉：先用 ask 问工程师，答复后带 answer \
                 （问题的 questionId）照答复改"
                    .into(),
            ));
        }
        let product = product_label(&project);
        let pages = if product == before {
            Vec::new()
        } else {
            self.pages(id)?
        };
        let tx = self.db.transaction()?;
        save_project(&tx, &project)?;
        for mut page in pages {
            if page.header.product != product {
                page.header.product = product.clone();
                save_page(&tx, id, &page, by, turn, None)?;
            }
        }
        tx.commit()?;
        Ok(project)
    }

    /// 直接指认或撤销。HTTP 和 MCP 把目录检查与文件摘要放在存储锁外。
    pub fn assign_file_role(
        &mut self,
        id: &str,
        by: &Actor,
        path: &str,
        role: Option<FileRole>,
    ) -> Result<()> {
        let folder = self.project_folder(id)?;
        let rel = folder_rel(path)?;
        let role = match role {
            Some(role) => {
                let source = folder.join(rel);
                if !source.is_file() {
                    return Err(StoreError::NotFound(format!("项目文件夹里的 {path}")));
                }
                Some((role, digest(&source)?))
            }
            None => None,
        };
        self.assign_checked_file_role(id, by, &folder, path, role)
    }

    /// 把锁外核对的用处和文件摘要写入；目录、路径和角色须属于同一次检查。
    pub fn assign_checked_file_role(
        &mut self,
        id: &str,
        by: &Actor,
        checked_folder: &Path,
        path: &str,
        role: Option<(FileRole, String)>,
    ) -> Result<()> {
        let folder = self.project_folder(id)?;
        if folder != checked_folder {
            return Err(StoreError::Conflict(
                "项目文件夹已更换，请重新核对文件用途后再确认".into(),
            ));
        }
        let rel = folder_rel(path)?;
        // 工程师对这份文件当前内容的指认，Agent 不能改；文件改过、指认已失效时可以重新指认。
        if !matches!(by, Actor::Engineer { .. }) {
            let previous: Option<(String, String, Option<String>)> = self
                .db
                .query_row(
                    "SELECT role, assigned_by, file_sha256 FROM folder_roles
                     WHERE project_id = ?1 AND path = ?2",
                    params![id, path],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some((previous_role, previous_by, previous_sha)) = previous
                && matches!(from_json::<Actor>(&previous_by)?, Actor::Engineer { .. })
            {
                let refused = || {
                    StoreError::Conflict(format!(
                        "{path} 的用处由工程师指认过，只能由工程师在资料页改"
                    ))
                };
                let Some((role, sha256)) = &role else {
                    return Err(refused());
                };
                if previous_sha.as_ref().is_none_or(|p| p == sha256) {
                    return if from_json::<FileRole>(&previous_role)? == *role {
                        Ok(())
                    } else {
                        Err(refused())
                    };
                }
            }
        }
        match role {
            Some((role, sha256)) => {
                if !folder.join(rel).is_file() {
                    return Err(StoreError::NotFound(format!("项目文件夹里的 {path}")));
                }
                self.db.execute(
                    "INSERT INTO folder_roles (project_id, path, role, assigned_by, file_sha256, bound_folder)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(project_id, path) DO UPDATE SET role = excluded.role,
                         assigned_by = excluded.assigned_by, file_sha256 = excluded.file_sha256,
                         bound_folder = excluded.bound_folder",
                    params![
                        id, path, to_json(&role)?, to_json(by)?, sha256,
                        folder_key(&folder.to_string_lossy()),
                    ],
                )?;
            }
            None => {
                self.db.execute(
                    "DELETE FROM folder_roles WHERE project_id = ?1 AND path = ?2",
                    params![id, path],
                )?;
            }
        }
        Ok(())
    }

    /// 文件夹项目的文件夹；不是文件夹项目时报错。
    pub fn project_folder(&self, id: &str) -> Result<PathBuf> {
        folder_of(&self.project(id)?)
    }

    /// 读文件夹状态要的存储内容。
    pub fn folder_snapshot(&self, id: &str) -> Result<FolderSnapshot> {
        let project = self.project(id)?;
        let folder = folder_of(&project)?;
        let mut stmt = self.db.prepare(
            "SELECT path, role, file_sha256 FROM folder_roles
             WHERE project_id = ?1 AND (file_sha256 IS NOT NULL OR bound_folder = ?2)
             ORDER BY path",
        )?;
        let rows = stmt.query_map(params![id, folder_key(&folder.to_string_lossy())], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        let mut assigned = Vec::new();
        let mut role_fingerprints = BTreeMap::new();
        for row in rows {
            let (path, role, sha256) = row?;
            if let Some(sha256) = sha256 {
                role_fingerprints.insert(path.clone(), sha256);
            }
            assigned.push((path, from_json(&role)?));
        }
        let revisions = self
            .revisions(id)?
            .into_iter()
            .map(|r| r.file.sha256)
            .collect();
        Ok(FolderSnapshot {
            imported: self.imported(&project)?,
            sources: self.folder_sources(id)?,
            project,
            folder,
            assigned,
            role_fingerprints,
            revisions,
        })
    }
}

/// 文件夹项目的修订复制到 `输出/<项目名称>_R<修订号>.xlsx`，返回没复制的原因。项目文件夹
/// 不在原位置时不写，免得把旧路径重建出来；已有同名文件时不覆盖，工程师可能正在 Excel 里改它。
pub(crate) fn write_output(project: &Project, rev: &Revision, bytes: &[u8]) -> Option<String> {
    let folder = Path::new(project.folder.as_deref()?);
    if !folder.is_dir() {
        return Some(format!("项目文件夹 {} 不在原位置", folder.display()));
    }
    let dir = folder.join(OUTPUT_DIR);
    let path = dir.join(format!("{}_R{}.xlsx", file_stem(&project.name), rev.number));
    let exists = || {
        // 同一修订的副本已在工程目录，重试不算跳过输出。
        let identical = path
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() == u64::from(rev.file.size))
            && digest(&path).is_ok_and(|sha| sha == rev.file.sha256);
        (!identical).then(|| format!("{} 已有同名文件，没有覆盖", path.display()))
    };
    let failed = |e: io::Error| Some(format!("写入 {} 失败：{e}", path.display()));
    if path.exists() {
        return exists();
    }
    if let Err(e) = fs::create_dir(&dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return failed(e);
    }
    let mut tmp = match NamedTempFile::new_in(&dir) {
        Ok(tmp) => tmp,
        Err(e) => return failed(e),
    };
    if let Err(e) = tmp.write_all(bytes) {
        return failed(e);
    }
    match tmp.persist_noclobber(&path) {
        Ok(_) => None,
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => exists(),
        Err(e) => failed(e.error),
    }
}

/// 把文件放进项目文件夹。同名同内容的跳过；同名不同内容时报冲突，一份都不放。
/// `take` 为真时把原文件移过去（须在同一磁盘），否则复制。
pub fn place_files(folder: &Path, files: &[Incoming], take: bool) -> Result<()> {
    if !folder.is_dir() {
        return Err(StoreError::NotFound(format!(
            "项目文件夹 {}",
            folder.display()
        )));
    }
    let mut todo = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let dest = folder.join(source_path(&file.rel)?);
        if files[..i]
            .iter()
            .any(|prior| prior.rel.to_lowercase() == file.rel.to_lowercase())
        {
            return Err(StoreError::Invalid(format!(
                "这次放进来的文件里「{}」重复",
                file.rel
            )));
        }
        if dest.exists() {
            if same_content(&file.path, &dest)? {
                continue;
            }
            return Err(StoreError::Conflict(format!(
                "项目文件夹里已有「{}」，内容与这次放进来的不同",
                file.rel
            )));
        }
        todo.push((file, dest));
    }
    for (file, dest) in todo {
        let parent = dest.parent().unwrap_or(folder);
        fs::create_dir_all(parent).map_err(io_at(parent))?;
        // 检查之后才出现的同名文件也不覆盖：Windows 上的改名会覆盖已有文件。
        let placed = if take {
            TempPath::try_from_path(&file.path)
                .and_then(|staged| staged.persist_noclobber(&dest).map_err(|e| e.error))
        } else {
            let tmp = NamedTempFile::new_in(parent).map_err(io_at(parent))?;
            fs::copy(&file.path, tmp.path()).map_err(io_at(&file.path))?;
            tmp.persist_noclobber(&dest).map(drop).map_err(|e| e.error)
        };
        placed.map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                StoreError::Conflict(format!("项目文件夹里已有「{}」", file.rel))
            } else {
                io_at(&dest)(e)
            }
        })?;
    }
    Ok(())
}

fn folder_of(project: &Project) -> Result<PathBuf> {
    project
        .folder
        .as_ref()
        .map(PathBuf::from)
        .ok_or_else(|| StoreError::Invalid(format!("项目 {} 没有项目文件夹", project.id)))
}

fn same_content(a: &Path, b: &Path) -> Result<bool> {
    let size = |p: &Path| fs::metadata(p).map(|m| m.len()).map_err(io_at(p));
    Ok(size(a)? == size(b)? && digest(a)? == digest(b)?)
}

/// 文件内容的 SHA-256。
pub(crate) fn digest(path: &Path) -> Result<String> {
    sop_ingest::file_sha256(path).map_err(ingest_error)
}

/// 读文件出的错保留路径和原因。
pub(crate) fn ingest_error(e: sop_ingest::IngestError) -> StoreError {
    match e {
        sop_ingest::IngestError::Io { path, source } => StoreError::Io { path, source },
        other => StoreError::Invalid(other.to_string()),
    }
}

/// 项目文件夹的规范写法：绝对路径，去掉 `.`、`..` 和末尾的分隔符。
fn folder_path(raw: &str) -> Result<String> {
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(StoreError::Invalid(format!(
            "项目文件夹要给绝对路径，收到的是「{raw}」"
        )));
    }
    normalized(path)?
        .into_os_string()
        .into_string()
        .map_err(|_| StoreError::Invalid(format!("路径「{raw}」含无法识别的字符")))
}

/// 绝对路径，去掉 `.`、`..` 和末尾的分隔符。
fn normalized(path: &Path) -> Result<PathBuf> {
    let absolute = std::path::absolute(path).map_err(io_at(path))?;
    Ok(absolute.components().collect())
}

/// 相对项目文件夹的路径，以 `/` 分隔，不能跳出文件夹。
fn folder_rel(rel: &str) -> Result<&Path> {
    if rel.contains('\\') {
        return Err(StoreError::Invalid(format!("文件路径「{rel}」要以 / 分隔")));
    }
    safe_rel(rel)
}

/// `text` 里单独写出了 `value`：前后各是开头结尾、空白、引号或标点；紧跟在开引号后的要一直到
/// 对应的闭引号，引号里的一段不能只取几个词。值本身不跨引号和列举的分隔符（整段
/// 「名称「甲」、型号「乙」」不算一个值）。句点不算分隔，免得「V1」从「V1.01」里截出来。
fn states_value(text: &str, value: &str) -> bool {
    const QUOTES: [(char, char); 7] = [
        ('「', '」'),
        ('『', '』'),
        ('“', '”'),
        ('‘', '’'),
        ('《', '》'),
        ('【', '】'),
        ('"', '"'),
    ];
    const BETWEEN: &str = "「」『』“”‘’\"'《》【】[]、，,；;";
    let apart = |c: Option<char>| {
        c.is_none_or(|c| c.is_whitespace() || BETWEEN.contains(c) || "：:。（）()".contains(c))
    };
    !value.is_empty()
        && !value.contains(|c| BETWEEN.contains(c))
        && text.match_indices(value).any(|(at, _)| {
            let before = text[..at].chars().next_back();
            let after = text[at + value.len()..].chars().next();
            match QUOTES.iter().find(|(open, _)| before == Some(*open)) {
                Some((_, close)) => after == Some(*close),
                None => apart(before) && apart(after),
            }
        })
}

/// 文件名里不能用的字符换成下划线。
fn file_stem(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect()
}
