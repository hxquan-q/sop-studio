//! 三维预览用到的两项能力：导出当前模型的显示网格，按一条视线拾取装配实例。
//! 显示网格只给界面看，实例身份只认 `view.pick` 在精确 B-Rep 上的结果。

use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use ts_rs::TS;

use super::{Renderer, STEP_TIMEOUT, join};
use crate::RenderError;
use crate::camera::{Vec3, dot, scale};
use crate::session::Session;

const GLB_MAGIC: [u8; 4] = *b"glTF";
/// 整机导出超时会杀掉会话，几十分钟的打开就白费了，所以比单步命令放宽。
const EXPORT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// 一条视线最先命中的装配实例。坐标用 SolidCraft 模型坐标：毫米，Z 轴朝上。
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PickHit {
    /// 装配实例路径，如 `2/16/22`，与新建项目时的实例路径同一套编号。
    pub occurrence: String,
    /// SolidCraft 给出的实例名，形如 `零件名:序号`。
    pub name: Option<String>,
    pub body: Option<String>,
    pub point: [f64; 3],
    pub normal: Option<[f64; 3]>,
    /// 从视线起点到命中点的距离，毫米。
    pub depth: Option<f64>,
}

impl Renderer {
    /// 把当前模型的显示网格导出为 GLB 写到 `out`。先写进会话可写的工作目录，核对文件头后再移过去，
    /// `out` 要么不出现，要么是完整文件。
    pub fn export_glb(&mut self, out: &Path) -> Result<(), RenderError> {
        self.shots += 1;
        let temp = self
            .work_dir
            .join(format!("viewer-{}-{}.glb", std::process::id(), self.shots));
        export(&mut self.session, &temp, out)
    }

    /// 沿一条视线拾取最近的装配实例，未命中返回 `None`。`origin`、`direction` 用 SolidCraft 模型坐标。
    pub fn pick_ray(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> Result<Option<PickHit>, RenderError> {
        pick(&mut self.session, origin, direction)
    }
}

/// 会话里用到的两种调用；测试用假会话替代 SolidCraft 子进程。
trait Mcp {
    fn tool(
        &mut self,
        name: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, RenderError>;
    fn command(&mut self, id: &str, params: Value, timeout: Duration)
    -> Result<Value, RenderError>;
}

impl Mcp for Session {
    fn tool(
        &mut self,
        name: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, RenderError> {
        Session::tool(self, name, arguments, timeout)
    }

    fn command(
        &mut self,
        id: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RenderError> {
        Session::command(self, id, params, timeout)
    }
}

fn export(mcp: &mut impl Mcp, temp: &Path, out: &Path) -> Result<(), RenderError> {
    let temp_text = temp
        .to_str()
        .ok_or_else(|| RenderError::Invalid("工作目录含有无法识别的字符".to_owned()))?;
    let result = mcp
        .tool(
            "export",
            json!({ "path": temp_text, "format": "glb" }),
            EXPORT_TIMEOUT,
        )
        .and_then(|_| {
            let mut head = [0u8; 4];
            fs::File::open(temp)?.read_exact(&mut head)?;
            if head != GLB_MAGIC {
                return Err(RenderError::Protocol("导出的文件不是 GLB".to_owned()));
            }
            Ok(fs::rename(temp, out)?)
        });
    if result.is_err() {
        // 导出失败时工作目录里可能留下半个文件；它本来就可能不存在。
        let _ = fs::remove_file(temp);
    }
    result
}

fn pick(mcp: &mut impl Mcp, origin: Vec3, direction: Vec3) -> Result<Option<PickHit>, RenderError> {
    let length = dot(direction, direction).sqrt();
    if !(length.is_finite() && length > 0.0) || origin.iter().any(|v| !v.is_finite()) {
        return Err(RenderError::Invalid("视线无效".to_owned()));
    }
    let dir = scale(direction, 1.0 / length);
    let value = mcp.command(
        "view.pick",
        json!({ "rays": [{ "origin": origin, "dir": dir }], "all": true }),
        STEP_TIMEOUT,
    )?;
    let entry = value
        .get("hits")
        .and_then(Value::as_array)
        .and_then(|entries| match entries.as_slice() {
            [entry] => Some(entry),
            _ => None,
        })
        .ok_or_else(|| RenderError::Protocol("view.pick 返回的命中数与射线数不符".to_owned()))?;
    nearest(entry)
}

/// `all: true` 时一条射线的命中按远近排列，取第一个。除 `point`、`occurrence` 外，
/// 整机上实际返回哪些字段待实测，缺了就留空。
fn nearest(entry: &Value) -> Result<Option<PickHit>, RenderError> {
    let item = match entry {
        Value::Null => return Ok(None),
        Value::Array(items) => match items.first() {
            Some(item) => item,
            None => return Ok(None),
        },
        _ => {
            return Err(RenderError::Protocol(
                "view.pick 的命中格式无法识别".to_owned(),
            ));
        }
    };
    let point = vec3(item.get("point"))
        .ok_or_else(|| RenderError::Protocol("view.pick 的命中缺少坐标".to_owned()))?;
    let path = item
        .get("occurrence")
        .and_then(Value::as_array)
        .and_then(|steps| steps.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
        .filter(|path| !path.is_empty())
        .ok_or_else(|| RenderError::Protocol("view.pick 的命中缺少装配实例".to_owned()))?;
    let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
    Ok(Some(PickHit {
        occurrence: join(&path),
        name: text("occurrence_name"),
        body: text("body"),
        point,
        normal: vec3(item.get("normal")),
        depth: item.get("depth").and_then(Value::as_f64),
    }))
}

fn vec3(value: Option<&Value>) -> Option<Vec3> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// 记下收到的调用；`export` 时把 `glb` 写到请求的路径。
    struct FakeSession {
        calls: Vec<(String, Value)>,
        reply: Value,
        glb: Option<Vec<u8>>,
    }

    impl FakeSession {
        fn new(reply: Value) -> Self {
            Self {
                calls: Vec::new(),
                reply,
                glb: None,
            }
        }
    }

    impl Mcp for FakeSession {
        fn tool(
            &mut self,
            name: &str,
            arguments: Value,
            _: Duration,
        ) -> Result<Value, RenderError> {
            if let (Some(bytes), Some(path)) = (&self.glb, arguments["path"].as_str()) {
                fs::write(path, bytes)?;
            }
            self.calls.push((name.to_owned(), arguments));
            Ok(self.reply.clone())
        }

        fn command(&mut self, id: &str, params: Value, _: Duration) -> Result<Value, RenderError> {
            self.calls.push((id.to_owned(), params));
            Ok(self.reply.clone())
        }
    }

    #[test]
    fn export_moves_checked_glb_into_place() -> TestResult {
        let dir = tempfile::tempdir()?;
        let (temp, out) = (dir.path().join("work.glb"), dir.path().join("model.glb"));
        let mut session = FakeSession::new(json!({}));
        session.glb = Some(b"glTF\x02\0\0\0payload".to_vec());
        export(&mut session, &temp, &out)?;
        assert_eq!(fs::read(&out)?, b"glTF\x02\0\0\0payload");
        assert!(!temp.exists());
        assert_eq!(session.calls.len(), 1);
        let (name, arguments) = &session.calls[0];
        assert_eq!(name, "export");
        assert_eq!(arguments["format"], "glb");
        assert_eq!(arguments["path"].as_str(), temp.to_str());
        Ok(())
    }

    #[test]
    fn export_rejects_other_files_and_leaves_nothing() -> TestResult {
        let dir = tempfile::tempdir()?;
        let (temp, out) = (dir.path().join("work.glb"), dir.path().join("model.glb"));
        let mut session = FakeSession::new(json!({}));
        session.glb = Some(b"PK\x03\x04".to_vec());
        let result = export(&mut session, &temp, &out);
        assert!(matches!(result, Err(RenderError::Protocol(_))));
        assert!(!temp.exists() && !out.exists());

        session.glb = None;
        let result = export(&mut session, &temp, &out);
        assert!(matches!(result, Err(RenderError::Io(_))), "没写出文件");
        assert!(!out.exists());
        Ok(())
    }

    #[test]
    fn pick_returns_nearest_instance() -> TestResult {
        let mut session = FakeSession::new(json!({ "hits": [[
            { "point": [1.0, 2.0, 44.8], "normal": [0, 0, 1], "depth": 211.8,
              "occurrence": [2, 16, 22], "occurrence_name": "壳体:1", "body": "壳体" },
            { "point": [1.0, 2.0, 17.15], "occurrence": [2, 4] }
        ]] }));
        let hit = pick(&mut session, [0.0, 0.0, 300.0], [0.0, 0.0, -2.0])?;
        assert_eq!(
            hit,
            Some(PickHit {
                occurrence: "2/16/22".to_owned(),
                name: Some("壳体:1".to_owned()),
                body: Some("壳体".to_owned()),
                point: [1.0, 2.0, 44.8],
                normal: Some([0.0, 0.0, 1.0]),
                depth: Some(211.8),
            })
        );
        let (id, params) = &session.calls[0];
        assert_eq!(id, "view.pick");
        assert_eq!(
            params,
            &json!({ "rays": [{ "origin": [0.0, 0.0, 300.0], "dir": [0.0, 0.0, -1.0] }], "all": true })
        );
        Ok(())
    }

    #[test]
    fn pick_miss_is_none() -> TestResult {
        for hits in [json!([null]), json!([[]])] {
            let mut session = FakeSession::new(json!({ "hits": hits }));
            assert_eq!(pick(&mut session, [0.0; 3], [1.0, 0.0, 0.0])?, None);
        }
        Ok(())
    }

    #[test]
    fn pick_rejects_bad_rays_and_replies() {
        let mut session = FakeSession::new(json!({ "hits": [] }));
        assert!(matches!(
            pick(&mut session, [0.0; 3], [0.0; 3]),
            Err(RenderError::Invalid(_))
        ));
        assert!(session.calls.is_empty(), "无效视线不发给 SolidCraft");
        assert!(matches!(
            pick(&mut session, [0.0; 3], [1.0, 0.0, 0.0]),
            Err(RenderError::Protocol(_))
        ));
        let mut session = FakeSession::new(json!({ "hits": [[{ "point": [0, 0, 0] }]] }));
        assert!(matches!(
            pick(&mut session, [0.0; 3], [1.0, 0.0, 0.0]),
            Err(RenderError::Protocol(_))
        ));
    }
}
