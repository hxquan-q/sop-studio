#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashCommand {
    Import {
        stp_path: String,
        bom_path: String,
        routing_path: String,
        product_code: String,
        bom_version: String,
    },
    AssignAccept(Option<usize>),
    AssignReject(usize),
    Confirm(String),
    Whoami { pe: String, qe: String },
    Approve { reason: Option<String> },
    Revise(String),
    Adopt,
    Pipeline,
    EvalStp(String),
    SnapshotStp { stp_path: String, out_path: String },
    ProbeMcp,
    LoadJob(String),
    GenerateSop,
    Signoff { pe: String, qe: String, reason: Option<String> },
    Release(Option<String>),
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
    let tokens = tokenize(trimmed)?;
    let cmd = tokens.first()?.as_str();
    let rest = trimmed
        .find(char::is_whitespace)
        .map(|index| trimmed[index..].trim())
        .unwrap_or("");

    match cmd {
        "/import" if tokens.len() == 6 => Some(SlashCommand::Import {
            stp_path: tokens[1].clone(),
            bom_path: tokens[2].clone(),
            routing_path: tokens[3].clone(),
            product_code: tokens[4].clone(),
            bom_version: tokens[5].clone(),
        }),
        "/assign" if tokens.len() == 3 && tokens[1] == "accept" => {
            if tokens[2] == "all" {
                Some(SlashCommand::AssignAccept(None))
            } else {
                Some(
                    parse_positive_index(&tokens[2])
                        .map(|index| SlashCommand::AssignAccept(Some(index)))
                        .unwrap_or(SlashCommand::Help),
                )
            }
        }
        "/assign" if tokens.len() == 3 && tokens[1] == "reject" => {
            Some(
                parse_positive_index(&tokens[2])
                    .map(SlashCommand::AssignReject)
                    .unwrap_or(SlashCommand::Help),
            )
        }
        "/confirm" if tokens.len() == 2 => Some(SlashCommand::Confirm(tokens[1].clone())),
        "/whoami" if tokens.len() == 3 => Some(SlashCommand::Whoami {
            pe: tokens[1].clone(),
            qe: tokens[2].clone(),
        }),
        "/approve" if tokens.len() == 1 => Some(SlashCommand::Approve { reason: None }),
        "/approve" if rest.starts_with("--clear ") || rest.starts_with("--clear\t") => {
            let reason = rest[7..].trim();
            Some(if reason.is_empty() {
                SlashCommand::Help
            } else {
                SlashCommand::Approve {
                    reason: Some(reason.to_string()),
                }
            })
        }
        "/approve" if rest.starts_with("--clear") => Some(SlashCommand::Help),
        "/revise" if !rest.is_empty() => Some(SlashCommand::Revise(rest.to_string())),
        "/adopt" if tokens.len() == 1 => Some(SlashCommand::Adopt),
        "/pipeline" if tokens.len() == 1 => Some(SlashCommand::Pipeline),
        "/eval" if tokens.len() == 2 => Some(SlashCommand::EvalStp(tokens[1].clone())),
        "/snapshot" => {
            if tokens.len() < 2 || tokens.len() > 3 {
                return Some(SlashCommand::Help);
            }
            Some(SlashCommand::SnapshotStp {
                stp_path: tokens[1].clone(),
                out_path: tokens
                    .get(2)
                    .cloned()
                    .unwrap_or_else(|| "solidcraft-snapshot.png".to_string()),
            })
        }
        "/mcp" if tokens.len() == 1 => Some(SlashCommand::ProbeMcp),
        "/job" if tokens.len() == 2 => Some(SlashCommand::LoadJob(tokens[1].clone())),
        "/gen" | "/generate" if tokens.len() == 1 => Some(SlashCommand::GenerateSop),
        "/sign" | "/signoff" => {
            let (names_part, reason) = if let Some((before, after)) = rest.split_once("--clear") {
                let r = after.trim();
                if r.is_empty() {
                    return Some(SlashCommand::Help);
                }
                (before.trim(), Some(r.to_string()))
            } else {
                (rest, None)
            };
            let names = tokenize(names_part).unwrap_or_default();
            if names.len() != 2 {
                return Some(SlashCommand::Help);
            }
            Some(SlashCommand::Signoff {
                pe: names[0].clone(),
                qe: names[1].clone(),
                reason,
            })
        }
        "/release" if tokens.len() <= 2 => {
            Some(SlashCommand::Release(tokens.get(1).cloned()))
        }
        "/models" | "/channels" if tokens.len() == 1 => Some(SlashCommand::RefreshModels),
        "/test" if tokens.len() == 3 => Some(SlashCommand::TestModel {
            provider: tokens[1].clone(),
            model: tokens[2].clone(),
        }),
        "/help" | "/?" if tokens.len() == 1 => Some(SlashCommand::Help),
        "/quit" | "/exit" if tokens.len() == 1 => Some(SlashCommand::Quit),
        _ => Some(SlashCommand::Help),
    }
}

fn parse_positive_index(value: &str) -> Option<usize> {
    value.parse::<usize>().ok().filter(|index| *index > 0)
}

fn tokenize(input: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut token_started = false;
    let mut characters = input.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\\' && in_quotes {
            if characters.peek().is_some_and(|next| *next == '"' || *next == '\\') {
                if let Some(escaped) = characters.next() {
                    current.push(escaped);
                }
            } else {
                current.push(character);
            }
            token_started = true;
        } else if character == '"' {
            in_quotes = !in_quotes;
            token_started = true;
        } else if character.is_whitespace() && !in_quotes {
            if token_started {
                tokens.push(std::mem::take(&mut current));
                token_started = false;
            }
        } else {
            current.push(character);
            token_started = true;
        }
    }
    if in_quotes {
        return None;
    }
    if token_started {
        tokens.push(current);
    }
    Some(tokens)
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
        assert_eq!(
            parse_input(r#"/eval "C:\work files\part.stp""#),
            Some(SlashCommand::EvalStp(r"C:\work files\part.stp".to_string()))
        );
        assert_eq!(parse_input("/mcp"), Some(SlashCommand::ProbeMcp));
        assert_eq!(
            parse_input("/job job-1149"),
            Some(SlashCommand::LoadJob("job-1149".to_string()))
        );
        assert_eq!(parse_input("/gen"), Some(SlashCommand::GenerateSop));
        assert_eq!(
            parse_input("/sign   张工   李工"),
            Some(SlashCommand::Signoff {
                pe: "张工".to_string(),
                qe: "李工".to_string(),
                reason: None,
            })
        );
        assert_eq!(
            parse_input("/sign 张工 李工 --clear 已复核公差"),
            Some(SlashCommand::Signoff {
                pe: "张工".to_string(),
                qe: "李工".to_string(),
                reason: Some("已复核公差".to_string()),
            })
        );
        assert_eq!(parse_input("/sign John Doe Jane"), Some(SlashCommand::Help));
        assert_eq!(
            parse_input("/test ch-deepseek deepseek-chat"),
            Some(SlashCommand::TestModel {
                provider: "ch-deepseek".to_string(),
                model: "deepseek-chat".to_string(),
            })
        );
    }

    #[test]
    fn parses_pipeline_commands_and_quoted_paths() {
        assert_eq!(
            parse_input(r#"/import "C:/models/drive unit.stp" "C:/data/parts list.xlsx" "C:/data/route sheet.xlsx" P-1 V2"#),
            Some(SlashCommand::Import {
                stp_path: "C:/models/drive unit.stp".to_string(),
                bom_path: "C:/data/parts list.xlsx".to_string(),
                routing_path: "C:/data/route sheet.xlsx".to_string(),
                product_code: "P-1".to_string(),
                bom_version: "V2".to_string(),
            })
        );
        assert_eq!(parse_input("/assign accept all"), Some(SlashCommand::AssignAccept(None)));
        assert_eq!(parse_input("/assign reject 3"), Some(SlashCommand::AssignReject(3)));
        assert_eq!(parse_input("/confirm job-1"), Some(SlashCommand::Confirm("job-1".to_string())));
        assert_eq!(
            parse_input("/whoami 张工 李工"),
            Some(SlashCommand::Whoami { pe: "张工".to_string(), qe: "李工".to_string() })
        );
        assert_eq!(
            parse_input("/approve --clear 已复核所有风险"),
            Some(SlashCommand::Approve { reason: Some("已复核所有风险".to_string()) })
        );
        assert_eq!(parse_input("/revise 增加扭矩值"), Some(SlashCommand::Revise("增加扭矩值".to_string())));
        assert_eq!(parse_input("/adopt"), Some(SlashCommand::Adopt));
        assert_eq!(parse_input("/release output file.xlsx"), Some(SlashCommand::Help));
        assert_eq!(
            parse_input("/release \"output file.xlsx\""),
            Some(SlashCommand::Release(Some("output file.xlsx".to_string())))
        );
        assert_eq!(parse_input("/pipeline"), Some(SlashCommand::Pipeline));
    }

    #[test]
    fn invalid_new_command_forms_return_help() {
        for input in [
            "/import one two three four",
            "/assign accept 0",
            "/assign maybe 2",
            "/confirm",
            "/whoami 张工",
            "/approve --clear",
            "/revise",
            "/adopt extra",
            "/pipeline extra",
        ] {
            assert_eq!(parse_input(input), Some(SlashCommand::Help), "{input}");
        }
    }
}
