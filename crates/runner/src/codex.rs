//! Noninteractive Codex jobs. Only a completed turn can finish a job successfully.
use harness_useful_kanban_protocol::{AgentConfig, Effort, JobEvent, JobStart, Runtime};
use serde_json::Value;

use crate::stream::{Finished, Item};
use crate::text::{MAX_DETAIL_BYTES, MAX_SUMMARY_BYTES, MAX_TEXT_BYTES, cut};

pub fn args(start: &JobStart) -> Result<Vec<String>, String> {
    start.agent.validate(start.role).map_err(|e| e.to_string())?;
    if start.agent
        != (AgentConfig {
            prompt: start.agent.prompt.clone(),
            ..Default::default()
        })
    {
        return Err("Codex only supports prompt in the role's agent settings".into());
    }
    if start.limits.max_cost_usd.is_some() {
        return Err("Codex reports token counts but cannot enforce a USD budget".into());
    }
    // Docker blocks nested bubblewrap. The container and its role-specific bind
    // mounts enforce isolation there. Never select this mode for a host process.
    let sandbox = match start.runtime {
        Runtime::Docker { .. } => "danger-full-access",
        Runtime::Process if start.role.writes() => "workspace-write",
        Runtime::Process => "read-only",
    };
    let mut args = [
        "exec",
        "--json",
        "--ephemeral",
        "--ignore-user-config",
        "--ignore-rules",
        "-c",
        "approval_policy=\"never\"",
        "--sandbox",
        sandbox,
    ]
    .map(String::from)
    .to_vec();
    if let Some(model) = &start.model {
        if model.is_empty() || model.starts_with('-') {
            return Err("invalid Codex model".into());
        }
        args.extend(["--model".into(), model.clone()]);
    }
    if let Some(effort) = start.effort {
        if effort == Effort::Max {
            return Err("Codex supports reasoning effort up to xhigh".into());
        }
        args.extend(["-c".into(), format!("model_reasoning_effort=\"{effort}\"")]);
    }
    args.push("-".into());
    Ok(args)
}

/// Add the board only after the Docker relay URL is known. The token stays in the environment.
pub fn add_board(args: &mut Vec<String>, start: &JobStart, board_url: &str) {
    if !start.mcp_token.is_empty() {
        let server = "harness-kanban-board";
        let token = crate::env::JOB_TOKEN_ENV;
        let url = board_url.trim_end_matches('/');
        args.splice(
            args.len() - 1..args.len() - 1,
            [
                "-c".into(),
                format!(r#"mcp_servers.{server}={{url="{url}/mcp",bearer_token_env_var="{token}"}}"#),
            ],
        );
    }
}

#[derive(Default)]
pub struct Turn {
    summary: String,
}

impl Turn {
    pub fn parse(&mut self, line: &str) -> Vec<Item> {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return vec![];
        };
        let item = &value["item"];
        let kind = item["type"].as_str();
        let event = match value["type"].as_str() {
            Some("turn.started") => JobEvent::Progress {
                text: "Codex started".into(),
            },
            Some("item.completed") if kind == Some("agent_message") => {
                let Some(text) = item["text"].as_str() else {
                    return vec![];
                };
                self.summary = cut(text, MAX_SUMMARY_BYTES);
                JobEvent::Message {
                    text: cut(text, MAX_TEXT_BYTES),
                }
            }
            Some("item.started") if kind == Some("command_execution") => JobEvent::Tool {
                name: "command".into(),
                detail: cut(item["command"].as_str().unwrap_or_default(), MAX_DETAIL_BYTES),
            },
            Some("turn.failed") => {
                return vec![Item::Finished(Finished {
                    is_error: true,
                    text: cut(
                        value["error"]["message"].as_str().unwrap_or("Codex turn failed"),
                        MAX_SUMMARY_BYTES,
                    ),
                })];
            }
            Some("turn.completed") => {
                let mut items = vec![];
                let usage = &value["usage"];
                if let (Some(input_tokens), Some(output_tokens)) =
                    (usage["input_tokens"].as_u64(), usage["output_tokens"].as_u64())
                {
                    items.push(Item::Event(JobEvent::Usage {
                        input_tokens,
                        output_tokens,
                        cost_usd: None,
                        turns: None,
                        duration_ms: None,
                    }));
                }
                items.push(Item::Finished(Finished {
                    is_error: false,
                    text: std::mem::take(&mut self.summary),
                }));
                return items;
            }
            _ => return vec![],
        };
        vec![Item::Event(event)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_not_success_and_a_failed_turn_reports_its_error() {
        let mut turn = Turn::default();
        assert!(turn.parse("not an event").is_empty());
        let message = turn.parse(r#"{"type":"item.completed","item":{"type":"agent_message","text":"working"}}"#);
        assert!(matches!(message.as_slice(), [Item::Event(JobEvent::Message { .. })]));
        let failed = turn.parse(r#"{"type":"turn.failed","error":{"message":"provider failed"}}"#);
        assert_eq!(
            failed,
            vec![Item::Finished(Finished {
                is_error: true,
                text: "provider failed".into()
            })]
        );
    }
}
