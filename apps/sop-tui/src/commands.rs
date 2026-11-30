#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashCommand {
    EvalStp(String),
    SnapshotStp { stp_path: String, out_path: String },
    ProbeMcp,
    LoadJob(String),
    GenerateSop,
    Signoff { pe: String, qe: String, reason: Option<String> },
    Release,
    RefreshModels,
    TestModel { provider: String, model: String },
    Help,
    Quit,
    Chat(String),
}

pub fn parse_input(raw: &str) -> Option<SlashCommand> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.starts_with('/') {
        return Some(SlashCommand::Chat(trimmed.to_string()));
    }

    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let cmd = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim();

    match cmd {
        "/eval" if !rest.is_empty() => Some(SlashCommand::EvalStp(strip_quotes(rest))),
        "/snapshot" => {
            let mut args = rest.split_whitespace();
            let stp = args.next()?;
            let out = args.next().unwrap_or("solidcraft-snapshot.png");
            Some(SlashCommand::SnapshotStp {
                stp_path: strip_quotes(stp),
                out_path: strip_quotes(out),
            })
        }
        "/mcp" => Some(SlashCommand::ProbeMcp),
        "/job" if !rest.is_empty() => Some(SlashCommand::LoadJob(rest.to_string())),
        "/gen" | "/generate" => Some(SlashCommand::GenerateSop),
        "/sign" | "/signoff" => {
            let mut args = rest.splitn(3, char::is_whitespace);
            let pe = args.next()?.trim().to_string();
            let qe = args.next()?.trim().to_string();
            if pe.is_empty() || qe.is_empty() {
                return Some(SlashCommand::Help);
            }
            let reason = args
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(SlashCommand::Signoff { pe, qe, reason })
        }
        "/release" => Some(SlashCommand::Release),
        "/models" | "/channels" => Some(SlashCommand::RefreshModels),
        "/test" => {
            let mut args = rest.split_whitespace();
            let provider = args.next()?.to_string();
            let model = args.next()?.to_string();
            Some(SlashCommand::TestModel { provider, model })
        }
        "/help" | "/?" => Some(SlashCommand::Help),
        "/quit" | "/exit" => Some(SlashCommand::Quit),
        _ => Some(SlashCommand::Help),
    }
}

fn strip_quotes(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slash_commands_and_plain_chat() {
        assert_eq!(parse_input("   "), None);
        assert_eq!(
            parse_input("把第三步扭矩改成 0.6 N·m"),
            Some(SlashCommand::Chat("把第三步扭矩改成 0.6 N·m".to_string()))
        );
        assert_eq!(
            parse_input("/eval \"C:/models/cavity.stp\""),
            Some(SlashCommand::EvalStp("C:/models/cavity.stp".to_string()))
        );
        assert_eq!(parse_input("/mcp"), Some(SlashCommand::ProbeMcp));
        assert_eq!(
            parse_input("/job job-1149"),
            Some(SlashCommand::LoadJob("job-1149".to_string()))
        );
        assert_eq!(parse_input("/gen"), Some(SlashCommand::GenerateSop));
        assert_eq!(
            parse_input("/sign 张工 李工 已复核公差"),
            Some(SlashCommand::Signoff {
                pe: "张工".to_string(),
                qe: "李工".to_string(),
                reason: Some("已复核公差".to_string()),
            })
        );
        assert_eq!(
            parse_input("/test ch-deepseek deepseek-chat"),
            Some(SlashCommand::TestModel {
                provider: "ch-deepseek".to_string(),
                model: "deepseek-chat".to_string(),
            })
        );
    }
}
