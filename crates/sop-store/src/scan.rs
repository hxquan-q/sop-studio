//! 扫描项目文件夹：列出文件，按内容认出每份文件的用处，判断资料齐没齐、导入后原件变没变。
//! 识别结果和摘要按路径和文件元数据缓存，同一份文件不重读。扫描不占用存储，
//! 调用方先在存储锁内取 [`FolderSnapshot`]。

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use sop_model::{FileRole, FolderFile, FolderImport, Layout, SourceState, StoredFile};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::create::is_step;
use crate::error::{Result, StoreError, io_at};
use crate::folder::{FolderSnapshot, OUTPUT_DIR, digest, ingest_error};

/// 往下最多列到第几层（文件夹本身是第 1 层）。
const MAX_DEPTH: usize = 4;
/// 最多列多少个条目（文件和子文件夹）。
const MAX_ENTRIES: usize = 2000;
/// 两代各容纳约两次完整扫描，避免普通跨项目切换就挤掉仍在用的识别结果。
const CACHE_GENERATION: usize = MAX_ENTRIES * 2;
/// 认路线 CSV 时最多读文件开头多少字节。
const ROUTE_HEAD: usize = 256 * 1024;

/// 识别结果和摘要的缓存，跨请求共用。
#[derive(Default)]
pub struct FolderCache(Mutex<CacheEntries>);

#[derive(Default)]
struct CacheEntries {
    current: HashMap<PathBuf, Known>,
    previous: HashMap<PathBuf, Known>,
}

impl CacheEntries {
    fn get(&mut self, path: &Path, version: FileVersion) -> Option<Known> {
        if let Some(entry) = self.current.get(path) {
            return (entry.version == version).then(|| entry.clone());
        }
        let (path, entry) = self.previous.remove_entry(path)?;
        if entry.version != version {
            return None;
        }
        let known = entry.clone();
        self.insert(path, entry);
        Some(known)
    }

    fn insert(&mut self, path: PathBuf, entry: Known) {
        if self.current.len() == CACHE_GENERATION && !self.current.contains_key(&path) {
            self.previous = std::mem::take(&mut self.current);
        }
        self.previous.remove(&path);
        self.current.insert(path, entry);
    }
}

#[derive(Clone)]
struct Known {
    version: FileVersion,
    recognition: Option<Recognition>,
    digest: Option<String>,
}

#[derive(Clone)]
struct Recognition {
    roles: Vec<FileRole>,
    /// ZIP 包：可能是 xlsx 修订文件，要比摘要。
    zip: bool,
}

/// 本次导入或调查所选原件的相对路径与扫描时的文件版本。失败后不自动重试同一版本。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Stamp(Vec<(String, FileVersion)>);

impl Stamp {
    /// 核对即将复制的句柄，不再按文件名查元数据，避免重新打开时换成另一份原件。
    pub fn matches_file(&self, rel: &str, source: &File) -> io::Result<bool> {
        let Some((_, expected)) = self.0.iter().find(|(name, _)| name == rel) else {
            return Ok(false);
        };
        let actual = source.metadata()?;
        Ok(
            actual.is_file()
                && FileVersion::from_metadata(&actual, actual.modified()?) == *expected,
        )
    }
}

/// 扫描结果。
pub struct FolderScan {
    pub files: Vec<FolderFile>,
    pub truncated: bool,
    pub missing: bool,
    pub outcome: ScanOutcome,
}

pub enum ScanOutcome {
    /// 已导入或资料还不齐。
    Settled(FolderImport),
    /// 资料齐了，可以导入。
    Ready(ImportPlan),
}

/// 资料齐了时要导入的原件。
pub struct ImportPlan {
    pub route: PlanFile,
    pub bom: PlanFile,
    pub geometry: PlanFile,
    /// 几何原件是 STEP；否则是实例清单。
    pub step: bool,
    /// 文件夹里恰好一份成品 SOP 时是它，用来认版式。
    pub sop: Option<PlanFile>,
    pub stamp: Stamp,
}

/// 缺少工艺路线时，显式调查只使用生产 BOM 和 STEP 原件。
pub struct InvestigationPlan {
    pub bom: PlanFile,
    pub step: PlanFile,
    pub stamp: Stamp,
}

pub struct PlanFile {
    /// 在项目文件夹里的相对路径。
    pub rel: String,
    pub path: PathBuf,
}

/// 大小和修改时间可被备份、同步工具保留。复用已经读到的元数据区分文件版本。
#[derive(Clone, Copy, PartialEq, Eq)]
struct FileVersion {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity_and_change: (u64, u64, i64, i64),
    #[cfg(not(unix))]
    created: Option<SystemTime>,
}

impl FileVersion {
    fn from_metadata(meta: &fs::Metadata, modified: SystemTime) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        Self {
            size: meta.len(),
            modified,
            #[cfg(unix)]
            identity_and_change: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
            // Stable Rust 在 Windows 没有文件 ID 与 change time；创建时间提供额外线索，不是字节凭证。
            #[cfg(not(unix))]
            created: meta.created().ok(),
        }
    }
}

struct Entry {
    rel: String,
    path: PathBuf,
    version: FileVersion,
}

struct ScannedFile {
    file: FolderFile,
    version: FileVersion,
}

impl ScannedFile {
    fn plan_file(&self, root: &Path) -> PlanFile {
        PlanFile {
            rel: self.file.path.clone(),
            path: root.join(&self.file.path),
        }
    }

    fn stamp_entry(&self) -> (String, FileVersion) {
        (self.file.path.clone(), self.version)
    }
}

impl FolderCache {
    fn get(&self, path: &Path, version: FileVersion) -> Known {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path, version)
            .unwrap_or(Known {
                version,
                recognition: None,
                digest: None,
            })
    }

    fn put(&self, path: &Path, known: Known) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_owned(), known);
    }

    /// 文件的识别结果；`want_digest` 时 ZIP 包附上摘要。文件已不在时为 `None`。
    fn known(
        &self,
        path: &Path,
        version: FileVersion,
        want_digest: bool,
    ) -> Result<Option<(Recognition, Option<String>)>> {
        let mut known = self.get(path, version);
        let mut fresh = false;
        let recognition = match known.recognition.take() {
            Some(r) => r,
            None => match recognize(path) {
                Ok(r) => {
                    fresh = true;
                    r
                }
                // Excel 保存时会建了又删临时文件。
                Err(StoreError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                    return Ok(None);
                }
                Err(e) => return Err(e),
            },
        };
        if want_digest && recognition.zip && known.digest.is_none() {
            known.digest = Some(digest(path)?);
            fresh = true;
        }
        known.recognition = Some(recognition.clone());
        let digest = known.digest.clone();
        if fresh {
            self.put(path, known);
        }
        Ok(Some((recognition, digest)))
    }

    /// 文件内容的摘要。
    fn digest(&self, path: &Path, version: FileVersion) -> Result<String> {
        let mut known = self.get(path, version);
        if let Some(d) = &known.digest {
            return Ok(d.clone());
        }
        let d = digest(path)?;
        known.digest = Some(d.clone());
        self.put(path, known);
        Ok(d)
    }
}

fn scan_files(
    snapshot: &FolderSnapshot,
    cache: &FolderCache,
) -> Result<(Vec<ScannedFile>, bool, bool)> {
    let root = &snapshot.folder;
    let missing = !root.is_dir();
    let (entries, truncated) = if missing {
        (Vec::new(), false)
    } else {
        list(root)?
    };
    let want_digest = !snapshot.revisions.is_empty();
    let mut files = Vec::with_capacity(entries.len());
    for entry in entries {
        let recognized = if in_output_dir(&entry.rel) {
            let mut roles = Vec::new();
            if want_digest {
                match zip_head(&entry.path) {
                    Ok(true)
                        if cache
                            .digest(&entry.path, entry.version)
                            .is_ok_and(|d| snapshot.revisions.contains(&d)) =>
                    {
                        roles.push(FileRole::Revision);
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(_) => {}
                }
            }
            roles
        } else {
            let (recognition, digest) = match cache.known(&entry.path, entry.version, want_digest) {
                Ok(Some(known)) => known,
                Ok(None) => continue,
                // 正被别的程序独占（如还在写入）：这次认不出，不记缓存，下次再认。
                Err(_) => (
                    Recognition {
                        roles: Vec::new(),
                        zip: false,
                    },
                    None,
                ),
            };
            let mut roles = recognition.roles;
            if digest.is_some_and(|d| snapshot.revisions.contains(&d)) {
                roles.push(FileRole::Revision);
            }
            roles
        };
        let assigned = snapshot
            .assigned
            .iter()
            .find(|(path, _)| *path == entry.rel)
            .filter(|(path, _)| {
                snapshot.role_fingerprints.get(path).is_none_or(|expected| {
                    cache
                        .digest(&entry.path, entry.version)
                        .is_ok_and(|actual| actual == *expected)
                })
            })
            .map(|(_, role)| *role);
        files.push(ScannedFile {
            file: FolderFile {
                path: entry.rel,
                size: u32::try_from(entry.version.size).unwrap_or(u32::MAX),
                modified: rfc3339(entry.version.modified)?,
                recognized,
                assigned,
                source: None,
            },
            version: entry.version,
        });
    }
    Ok((files, truncated, missing))
}

/// 扫描项目文件夹。导入过的项目对比原件，没导入的判断资料齐没齐。
pub fn scan_folder(snapshot: &FolderSnapshot, cache: &FolderCache) -> Result<FolderScan> {
    let root = &snapshot.folder;
    let (mut files, truncated, missing) = scan_files(snapshot, cache)?;
    let mut changed = Vec::new();
    for (rel, stored) in &snapshot.sources {
        let state = source_state(cache, root, rel, stored)?;
        if state != Some(SourceState::Current) {
            changed.push(rel.clone());
        }
        if let Some(entry) = files.iter_mut().find(|entry| entry.file.path == *rel) {
            entry.file.source = Some(state.unwrap_or(SourceState::Changed));
        }
    }
    let outcome = if snapshot.imported {
        ScanOutcome::Settled(FolderImport::Imported { changed })
    } else if !changed.is_empty() {
        ScanOutcome::Settled(FolderImport::Failed {
            reason: format!(
                "调查原件已更改或缺失：{}。请恢复原件或另建项目",
                changed.join("、")
            ),
            diagnostic: None,
        })
    } else {
        match plan(root, &files) {
            // 列出的部分各恰好一份，不说明没列出的部分里没有别的。
            ScanOutcome::Ready(_) if truncated => ScanOutcome::Settled(FolderImport::Waiting {
                missing: Vec::new(),
                duplicated: Vec::new(),
                ambiguous: Vec::new(),
            }),
            outcome => outcome,
        }
    };
    Ok(FolderScan {
        files: files.into_iter().map(|entry| entry.file).collect(),
        truncated,
        missing,
        outcome,
    })
}

/// 独立查看一份 STEP 时，文件来自当前项目的完整扫描。不能取代正式导入的归档。
pub fn standalone_step(
    snapshot: &FolderSnapshot,
    cache: &FolderCache,
) -> Result<(PathBuf, String)> {
    if snapshot.imported || !snapshot.project.route.is_empty() || !snapshot.sources.is_empty() {
        return Err(StoreError::Invalid("请核对项目归档的 STEP 原件".into()));
    }
    let (files, truncated, missing) = scan_files(snapshot, cache)?;
    if missing || truncated {
        return Err(StoreError::Conflict("项目文件夹缺失或没有列全".into()));
    }
    let (by_role, _) = group_files(&files);
    let Some([step]) = by_role.get(&FileRole::Step).map(Vec::as_slice) else {
        return Err(StoreError::Invalid(
            "独立查看需要一份明确的 STEP 原件".into(),
        ));
    };
    if step.file.recognized != [FileRole::Step] || by_role.contains_key(&FileRole::Assembly) {
        return Err(StoreError::Invalid("请核对 STEP 文件内容和装配来源".into()));
    }
    let path = snapshot.folder.join(&step.file.path);
    let canonical = path.canonicalize().map_err(io_at(&path))?;
    if !canonical.starts_with(
        snapshot
            .folder
            .canonicalize()
            .map_err(io_at(&snapshot.folder))?,
    ) {
        return Err(StoreError::Invalid("STEP 原件须位于项目文件夹".into()));
    }
    let hash = digest(&canonical)?;
    Ok((canonical, hash))
}

/// 仅在未导入且只缺工艺路线时，由调用方显式请求调查。
pub fn investigation_plan(
    snapshot: &FolderSnapshot,
    cache: &FolderCache,
) -> Result<InvestigationPlan> {
    if snapshot.imported {
        return Err(StoreError::Conflict("项目已正式导入资料".into()));
    }
    let (files, truncated, missing) = scan_files(snapshot, cache)?;
    if missing {
        return Err(StoreError::NotFound("项目文件夹".into()));
    }
    if truncated {
        return Err(StoreError::Conflict("项目文件夹没有列全，不能调查".into()));
    }
    let (by_role, ambiguous) = group_files(&files);
    if !ambiguous.is_empty() {
        return Err(StoreError::Conflict(format!(
            "请先指认文件用途：{}",
            ambiguous.join("、")
        )));
    }
    if by_role.contains_key(&FileRole::Route) {
        return Err(StoreError::Conflict("已有工艺路线，请走正式导入".into()));
    }
    let Some([bom]) = by_role.get(&FileRole::Bom).map(Vec::as_slice) else {
        return Err(StoreError::Conflict("调查需要且只能有一份生产 BOM".into()));
    };
    // 指认可以消除角色歧义，但不能把成品或修订当作原始 BOM。
    let recognized = &bom.file.recognized;
    if !recognized.contains(&FileRole::Bom)
        || recognized.contains(&FileRole::FinishedSop)
        || recognized.contains(&FileRole::Revision)
    {
        return Err(StoreError::Conflict("请提供独立的生产 BOM 原件".into()));
    }
    let Some([step]) = by_role.get(&FileRole::Step).map(Vec::as_slice) else {
        return Err(StoreError::Conflict(
            "调查需要且只能有一份 STEP 原件".into(),
        ));
    };
    if by_role.contains_key(&FileRole::Assembly) || step.file.recognized != [FileRole::Step] {
        return Err(StoreError::Conflict(
            "调查只接受一份 STEP 原件，不接受实例清单".into(),
        ));
    }
    Ok(InvestigationPlan {
        bom: bom.plan_file(&snapshot.folder),
        step: step.plan_file(&snapshot.folder),
        stamp: Stamp(vec![bom.stamp_entry(), step.stamp_entry()]),
    })
}

/// 文件夹里唯一的成品 SOP 对上公司库里恰好一个版式时返回它。
pub fn finished_sop_layout(path: &Path, layouts: &[Layout]) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let book = sop_writer::SourceBook::open(&bytes).ok()?;
    let sheets = sop_writer::recognize(&book, layouts).ok()?;
    let mut ids: BTreeSet<&str> = sheets
        .iter()
        .filter(|s| book.operation_template_candidate(s))
        .flat_map(|s| s.matches.iter().map(String::as_str))
        .collect();
    if ids.len() == 1 {
        ids.pop_first().map(str::to_owned)
    } else {
        None
    }
}

/// 指认前核对 `rel` 是扫描列出的写法：大小写不同、`a/./b` 这类写法在 Windows 上也指到同一份
/// 文件，但扫描按列出的路径对指认，那样的指认永远不生效。要列目录，在存储锁外调用。
pub fn require_listed(root: &Path, rel: &str) -> Result<()> {
    if root.is_dir() && list(root)?.0.iter().any(|e| e.rel == rel) {
        Ok(())
    } else {
        Err(StoreError::NotFound(format!("项目文件夹里的 {rel}")))
    }
}

/// 工艺资料按项目原件的扫描范围发现，不触发导入，也不把输出当作标准。
pub fn process_files(root: &Path) -> Result<(Vec<String>, bool)> {
    if !root.symlink_metadata().map_err(io_at(root))?.is_dir() {
        return Err(StoreError::Invalid("请先选择项目文件夹原目录".into()));
    }
    let (entries, truncated) = list(root)?;
    let files = entries
        .into_iter()
        .map(|e| e.rel)
        .filter(|rel| {
            !in_output_dir(rel)
                && Path::new(rel).extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("xlsx") || ext.eq_ignore_ascii_case("zip")
                })
        })
        .collect();
    Ok((files, truncated))
}

/// 只有扫描中实际存在的路径才可指认；将用途绑定到当前文件的字节内容。
pub fn listed_file_sha256(root: &Path, rel: &str) -> Result<String> {
    require_listed(root, rel)?;
    digest(&root.join(rel)).map_err(|_| {
        StoreError::Invalid(format!("读不到项目文件夹里的「{rel}」，请确认文件保存完成"))
    })
}

/// 广度优先列出文件，浅层的先列，超出层数或条目数时停下并标出没列全。
fn list(root: &Path) -> Result<(Vec<Entry>, bool)> {
    let mut out = Vec::new();
    let mut seen = 0usize;
    let mut truncated = false;
    let mut queue = VecDeque::from([(String::new(), 1usize)]);
    // 出错的子文件夹和条目跳过，不让整次扫描失败；列出后被删的不算，其余算没列全。
    'walk: while let Some((rel, depth)) = queue.pop_front() {
        let dir = root.join(&rel);
        let read = match fs::read_dir(&dir) {
            Ok(read) => read,
            Err(e) if rel.is_empty() => return Err(io_at(&dir)(e)),
            Err(e) => {
                truncated |= e.kind() != io::ErrorKind::NotFound;
                continue;
            }
        };
        let mut entries = Vec::new();
        for entry in read {
            match entry {
                Ok(entry) => entries.push(entry),
                Err(_) => truncated = true,
            }
        }
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            // 不是合法 Unicode 的文件名无法用 `/` 路径指认，不列。
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || name.starts_with("~$") {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            seen += 1;
            if seen > MAX_ENTRIES {
                truncated = true;
                break 'walk;
            }
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    queue.push_back((child, depth + 1));
                } else {
                    truncated = true;
                }
            } else if kind.is_file()
                && let Ok(meta) = entry.metadata()
                && let Ok(modified) = meta.modified()
            {
                out.push(Entry {
                    rel: child,
                    path: entry.path(),
                    version: FileVersion::from_metadata(&meta, modified),
                });
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok((out, truncated))
}

/// Studio 写进输出目录的文件只列出并按摘要核对修订，不作为受控原件参与角色识别。
fn in_output_dir(rel: &str) -> bool {
    rel.strip_prefix(OUTPUT_DIR)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn zip_head(path: &Path) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 4];
    let mut read = 0;
    while read < magic.len() {
        let n = file.read(&mut magic[read..])?;
        if n == 0 {
            return Ok(false);
        }
        read += n;
    }
    Ok(&magic == b"PK\x03\x04")
}

/// 按内容识别，不看扩展名和文件名：STEP 看文件头；路线、BOM 用导入时的解析试读；
/// 成品 SOP 看有没有像作业指导书的工作表；JSON 试读成 SolidCraft 实例清单。
fn recognize(path: &Path) -> Result<Recognition> {
    let mut head = Vec::with_capacity(512);
    File::open(path)
        .and_then(|f| f.take(512).read_to_end(&mut head))
        .map_err(io_at(path))?;
    if is_step(&head) {
        return Ok(Recognition {
            roles: vec![FileRole::Step],
            zip: false,
        });
    }
    let zip = head.starts_with(b"PK\x03\x04");
    let mut roles = Vec::new();
    if sop_ingest::is_workbook(path).map_err(ingest_error)? {
        let finished = zip && finished_sop(path);
        let route = if finished {
            sop_ingest::recognize_route(path)
        } else {
            sop_ingest::read_route(path).is_ok()
        };
        if route {
            roles.push(FileRole::Route);
        }
        if sop_ingest::read_bom(path).is_ok() {
            roles.push(FileRole::Bom);
        }
        if finished {
            roles.push(FileRole::FinishedSop);
        }
    } else if json_like(&head) {
        if fs::read(path).is_ok_and(|bytes| sop_ingest::read_occurrences(&bytes).is_ok()) {
            roles.push(FileRole::Assembly);
        }
    } else if route_head(path)? {
        roles.push(FileRole::Route);
    }
    Ok(Recognition { roles, zip })
}

/// 只读开头一段认路线 CSV，任意大的文本文件也不整份读进内存。读不完时截到最后一个换行，
/// 免得半行被当成坏行。
fn route_head(path: &Path) -> Result<bool> {
    let mut head = Vec::new();
    File::open(path)
        .and_then(|f| f.take(ROUTE_HEAD as u64 + 1).read_to_end(&mut head))
        .map_err(io_at(path))?;
    if head.len() > ROUTE_HEAD {
        head.truncate(ROUTE_HEAD);
        let Some(end) = head.iter().rposition(|&b| b == b'\n') else {
            return Ok(false);
        };
        head.truncate(end + 1);
    }
    Ok(sop_ingest::read_route_csv(&head).is_ok())
}

fn json_like(head: &[u8]) -> bool {
    let text = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    matches!(text.trim_ascii_start().first(), Some(b'{' | b'['))
}

/// 仅按表头标注候选；含工序页的混合工作簿仍按原规则识别。
pub fn process_header<'a>(cells: impl Iterator<Item = &'a str>) -> Option<&'static str> {
    let labels: BTreeSet<_> = cells.map(str::trim).collect();
    if labels.contains("标准工艺") && labels.contains("岗位名称") {
        Some("parameters")
    } else if labels.contains("基线要求")
        && (labels.contains("环节") || labels.contains("工序小类"))
    {
        Some("baseline")
    } else {
        None
    }
}

fn finished_sop(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let Ok(book) = sop_writer::SourceBook::open(&bytes) else {
        return false;
    };
    let Ok(sheets) = sop_writer::recognize(&book, &[]) else {
        return false;
    };
    if !sheets.iter().any(|s| s.sop) {
        return false;
    }
    // 只有整本均为标准、封面、修订或流程页才排除。混合簿原有的工序页不要求特定标题。
    let mut standard = false;
    for (entry, recognized) in book.sheets().iter().zip(sheets) {
        let Ok(sheet) = book.sheet_xml(&entry.name) else {
            return true;
        };
        let mut rows = BTreeMap::<_, Vec<String>>::new();
        for (at, _) in sheet.cells().take_while(|(at, _)| at.row <= 16) {
            if let Ok(Some(text)) = sheet.cell_text(at, book.shared_strings()) {
                rows.entry(at.row).or_default().push(text);
            }
        }
        if rows
            .values()
            .any(|row| process_header(row.iter().map(String::as_str)).is_some())
        {
            standard = true;
        } else if recognized.sop
            && !matches!(entry.name.trim(), "封面" | "修订页")
            && !rows.values().any(|row| {
                row.iter().any(|v| v.trim() == "工序名称")
                    && row.iter().any(|v| v.trim() == "流程图")
            })
        {
            return true;
        }
    }
    !standard
}

/// 归档时的原件现在怎样：不见了为 `None`。
fn source_state(
    cache: &FolderCache,
    root: &Path,
    rel: &str,
    stored: &StoredFile,
) -> Result<Option<SourceState>> {
    let path = root.join(rel);
    let meta = match fs::metadata(&path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_at(&path)(e)),
    };
    if meta.len() != u64::from(stored.size) {
        return Ok(Some(SourceState::Changed));
    }
    let modified = meta.modified().map_err(io_at(&path))?;
    let same = cache.digest(&path, FileVersion::from_metadata(&meta, modified))? == stored.sha256;
    Ok(Some(if same {
        SourceState::Current
    } else {
        SourceState::Changed
    }))
}

/// 按「指认优先、否则识别」分组，同时列出认不准的文件。
fn group_files(files: &[ScannedFile]) -> (BTreeMap<FileRole, Vec<&ScannedFile>>, Vec<String>) {
    let mut ambiguous = Vec::new();
    let mut by_role: BTreeMap<FileRole, Vec<&ScannedFile>> = BTreeMap::new();
    for entry in files {
        let file = &entry.file;
        let role = match (file.assigned, file.recognized.as_slice()) {
            (Some(role), _) => role,
            (None, [role]) => *role,
            (None, []) => continue,
            (None, _) => {
                ambiguous.push(file.path.clone());
                continue;
            }
        };
        by_role.entry(role).or_default().push(entry);
    }
    (by_role, ambiguous)
}

/// 路线、BOM 各恰好一份，STEP 和实例清单合起来恰好一份，且没有认不准的文件时就绪。
fn plan(root: &Path, files: &[ScannedFile]) -> ScanOutcome {
    let (by_role, ambiguous) = group_files(files);
    let of = |role: FileRole| by_role.get(&role).map_or(&[][..], Vec::as_slice);
    let mut missing = Vec::new();
    let mut duplicated = Vec::new();
    for role in [FileRole::Route, FileRole::Bom] {
        match of(role).len() {
            0 => missing.push(role),
            1 => {}
            _ => duplicated.push(role),
        }
    }
    let (steps, assemblies) = (of(FileRole::Step), of(FileRole::Assembly));
    match steps.len() + assemblies.len() {
        0 => missing.push(FileRole::Step),
        1 => {}
        _ => {
            for (role, found) in [(FileRole::Step, steps), (FileRole::Assembly, assemblies)] {
                if !found.is_empty() {
                    duplicated.push(role);
                }
            }
        }
    }
    let sop = match of(FileRole::FinishedSop) {
        [file] => Some(*file),
        _ => None,
    };
    match (
        of(FileRole::Route).first(),
        of(FileRole::Bom).first(),
        steps.first().or(assemblies.first()),
    ) {
        (Some(route), Some(bom), Some(geometry))
            if missing.is_empty() && duplicated.is_empty() && ambiguous.is_empty() =>
        {
            ScanOutcome::Ready(ImportPlan {
                route: route.plan_file(root),
                bom: bom.plan_file(root),
                geometry: geometry.plan_file(root),
                step: !steps.is_empty(),
                sop: sop.map(|entry| entry.plan_file(root)),
                stamp: Stamp(
                    [*route, *bom, *geometry]
                        .into_iter()
                        .chain(sop)
                        .map(ScannedFile::stamp_entry)
                        .collect(),
                ),
            })
        }
        _ => ScanOutcome::Settled(FolderImport::Waiting {
            missing,
            duplicated,
            ambiguous,
        }),
    }
}

fn rfc3339(at: SystemTime) -> Result<String> {
    OffsetDateTime::from(at)
        .format(&Rfc3339)
        .map_err(|e| StoreError::Invalid(format!("时间格式化失败：{e}")))
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use crate::Store;

    #[test]
    fn normal_folder_renames_do_not_unboundedly_grow_recognition_cache()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::TempDir::new()?;
        let mut store = Store::open(dir.path().join("data"))?;
        let folder = dir.path().join("project");
        let project = store.open_folder(folder.to_str().ok_or("non-UTF-8 fixture")?)?;
        let route = folder.join("route.csv");
        fs::write(&route, "工序路线表\n工序号,工序名称\nA01,装配支架\n")?;
        let mut working = folder.join("notes-0");
        fs::create_dir(&working)?;
        let per_folder = MAX_ENTRIES / 2;
        for file in 0..per_folder {
            fs::write(working.join(format!("note-{file}.txt")), "工程变更说明\n")?;
        }

        let snapshot = store.folder_snapshot(&project.id)?;
        let cache = FolderCache::default();
        let route_meta = fs::metadata(&route)?;
        let route_version = FileVersion::from_metadata(&route_meta, route_meta.modified()?);
        let expected_digest = cache.digest(&route, route_version)?;
        for revision in 1..=10 {
            let next = folder.join(format!("notes-{revision}"));
            fs::rename(&working, &next)?;
            working = next;
            let scan = scan_folder(&snapshot, &cache)?;
            assert!(!scan.truncated);
            assert_eq!(scan.files.len(), per_folder + 1);
            assert_eq!(
                scan.files
                    .iter()
                    .find(|file| file.path == "route.csv")
                    .map(|file| file.recognized.as_slice()),
                Some([FileRole::Route].as_slice())
            );
        }
        let hot = cache.get(&route, route_version);
        assert_eq!(hot.digest.as_deref(), Some(expected_digest.as_str()));
        assert!(hot.recognition.is_some());
        let entries = cache.0.lock().map_err(|_| "cache lock poisoned")?;
        let total = entries.current.len() + entries.previous.len();
        assert!(
            total <= MAX_ENTRIES * 4,
            "{total} cached paths even though each scan saw only {}",
            per_folder + 1
        );
        Ok(())
    }
}
