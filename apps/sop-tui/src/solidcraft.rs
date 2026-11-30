use crate::types::{McpToolInfo, SolidCraftBody, SolidCraftEvalSummary};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

pub fn resolve_solidcraft_cli(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    if let Ok(env_path) = std::env::var("SOLIDCRAFT_CLI_BIN") {
        let pb = PathBuf::from(env_path);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let bin_names = [
        "solidcraft-cli-x86_64-pc-windows-msvc.exe",
        "solidcraft-cli-x86_64-unknown-linux-gnu",
        "solidcraft-cli-aarch64-apple-darwin",
        "solidcraft-cli.exe",
        "solidcraft-cli",
    ];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for name in bin_names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.as_os_str().is_empty() || dir == Path::new(".") {
                continue;
            }
            for name in ["solidcraft-cli.exe", "solidcraft-cli"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

pub async fn eval_stp_file(
    cli_path: &Path,
    stp_path: &str,
) -> Result<SolidCraftEvalSummary, String> {
    let out_file = std::env::temp_dir().join(format!(
        "sop-tui-eval-{}.json",
        std::process::id()
    ));
    let output = Command::new(cli_path)
        .arg("eval")
        .arg(stp_path)
        .arg("--json-out")
        .arg(&out_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| format!("启动 solidcraft-cli 失败: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("solidcraft-cli eval 失败: {}", stderr.trim()));
    }

    let raw = tokio::fs::read_to_string(&out_file)
        .await
        .map_err(|e| format!("读取 eval 输出失败: {e}"))?;
    let _ = tokio::fs::remove_file(&out_file).await;
    parse_eval_json(stp_path, &raw)
}

pub async fn snapshot_stp_file(
    cli_path: &Path,
    stp_path: &str,
    out_path: &str,
) -> Result<String, String> {
    let output = Command::new(cli_path)
        .arg("snapshot")
        .arg(stp_path)
        .arg("--out")
        .arg(out_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| format!("启动 solidcraft-cli snapshot 失败: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("solidcraft-cli snapshot 失败: {}", stderr.trim()));
    }
    Ok(out_path.to_string())
}

pub async fn probe_mcp_tools(cli_path: &Path) -> Result<Vec<McpToolInfo>, String> {
    let mut child = Command::new(cli_path)
        .args(["mcp", "--compact"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动 solidcraft-cli mcp 失败: {e}"))?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "无法打开 solidcraft-cli mcp stdin".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法打开 solidcraft-cli mcp stdout".to_string())?;

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "sop-tui", "version": "0.1.0" }
        }
    });
    let list_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });

    let payload = format!("{init_req}\n{list_req}\n");
    stdin
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| format!("写入 MCP 请求失败: {e}"))?;
    let _ = stdin.flush().await;
    drop(stdin);

    let mut reader = BufReader::new(stdout).lines();
    let mut tools = Vec::new();
    while let Ok(Some(line)) = reader.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed)
            && val.get("id").and_then(Value::as_i64) == Some(2)
        {
            if let Some(arr) = val
                .get("result")
                .and_then(|r| r.get("tools"))
                .and_then(Value::as_array)
            {
                for item in arr {
                    if let Some(name) = item.get("name").and_then(Value::as_str) {
                        let description = item
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        tools.push(McpToolInfo {
                            name: name.to_string(),
                            description,
                        });
                    }
                }
            }
            break;
        }
    }

    let _ = child.kill().await;
    Ok(tools)
}

pub fn parse_eval_json(source_path: &str, raw: &str) -> Result<SolidCraftEvalSummary, String> {
    let val: Value =
        serde_json::from_str(raw).map_err(|e| format!("解析 SolidCraft eval JSON 失败: {e}"))?;
    let mut bodies = Vec::new();
    let list = val
        .get("bodies")
        .and_then(Value::as_array)
        .or_else(|| val.get("solids").and_then(Value::as_array));

    if let Some(arr) = list {
        for (idx, item) in arr.iter().enumerate() {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("body_{idx}"));
            let min = parse_vec3(item.get("bbox").and_then(|b| b.get("min")))
                .or_else(|| parse_vec3(item.get("min")))
                .unwrap_or([0.0, 0.0, 0.0]);
            let max = parse_vec3(item.get("bbox").and_then(|b| b.get("max")))
                .or_else(|| parse_vec3(item.get("max")))
                .unwrap_or([0.0, 0.0, 0.0]);
            bodies.push(SolidCraftBody { name, min, max });
        }
    }

    let raw_summary = format!("{} B-Rep entities", bodies.len());
    Ok(SolidCraftEvalSummary {
        source_path: source_path.to_string(),
        bodies,
        raw_summary,
    })
}

fn parse_vec3(v: Option<&Value>) -> Option<[f64; 3]> {
    let arr = v?.as_array()?;
    if arr.len() < 3 {
        return None;
    }
    Some([arr[0].as_f64()?, arr[1].as_f64()?, arr[2].as_f64()?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_solidcraft_eval_bodies_and_dimensions() {
        let sample = r#"{
            "bodies": [
                { "name": "SGR-1149-HOUSING", "bbox": { "min": [0, 0, 0], "max": [120.5, 80.0, 45.0] } },
                { "name": "M2_5X6_SCREW", "min": [10, 10, 45], "max": [12.5, 12.5, 51] }
            ]
        }"#;
        let summary = parse_eval_json("cavity.stp", sample);
        assert!(summary.is_ok());
        if let Ok(s) = summary {
            assert_eq!(s.bodies.len(), 2);
            assert_eq!(s.bodies[0].name, "SGR-1149-HOUSING");
            assert_eq!(s.bodies[0].size_mm(), [120.5, 80.0, 45.0]);
            assert_eq!(s.bodies[1].size_mm(), [2.5, 2.5, 6.0]);
        }
    }
}
