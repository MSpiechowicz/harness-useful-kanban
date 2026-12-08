//! Reads the agent's `--output-format stream-json` output: one JSON object per line, turned into job events.
//!
//! The shapes are Claude Code's and may change; anything not recognised is ignored, never an error.

use harness_useful_kanban_protocol::JobEvent;
use serde_json::Value;

use crate::text::{MAX_DETAIL_BYTES, MAX_SUMMARY_BYTES, MAX_TEXT_BYTES, cut};

/// The `result` line: how the agent says it is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub is_error: bool,
    /// The agent's closing words, or the reason it stopped.
    pub text: String,
}

/// What one line of output means.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Event(JobEvent),
    Finished(Finished),
}

/// The tool input fields that say best what a tool call does, in order of preference.
const DETAIL_KEYS: [&str; 7] = ["command", "file_path", "path", "pattern", "url", "query", "description"];

/// The items one line holds, in order. A line that is not JSON, or not one of the shapes below, holds none.
pub fn parse(line: &str) -> Vec<Item> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };

    match value["type"].as_str() {
        Some("system") => system(&value),
        Some("assistant") => assistant(&value),
        Some("result") => result(&value),
        _ => Vec::new(),
    }
}

fn system(value: &Value) -> Vec<Item> {
    if value["subtype"].as_str() != Some("init") {
        return Vec::new();
    }

    let text = match value["model"].as_str() {
        Some(model) => format!("Claude Code started with {model}"),
        None => "Claude Code started".to_owned(),
    };

    vec![Item::Event(JobEvent::Progress {
        text: cut(&text, MAX_TEXT_BYTES),
    })]
}

fn assistant(value: &Value) -> Vec<Item> {
    let Some(content) = value["message"]["content"].as_array() else {
        return Vec::new();
    };

    content
        .iter()
        .filter_map(|block| match block["type"].as_str() {
            Some("text") => {
                let text = block["text"].as_str()?.trim();

                (!text.is_empty()).then(|| {
                    Item::Event(JobEvent::Message {
                        text: cut(text, MAX_TEXT_BYTES),
                    })
                })
            }
            Some("tool_use") => Some(Item::Event(JobEvent::Tool {
                name: cut(block["name"].as_str()?, MAX_DETAIL_BYTES),
                detail: tool_detail(&block["input"]),
            })),
            _ => None,
        })
        .collect()
}

/// What a tool call acts on: its command, file or pattern, else the input as compact JSON.
fn tool_detail(input: &Value) -> String {
    let named = DETAIL_KEYS.iter().find_map(|key| input[*key].as_str());

    let detail = match (named, input) {
        (Some(text), _) => text.to_owned(),
        (None, Value::Null) => String::new(),
        (None, other) => other.to_string(),
    };

    cut(&detail, MAX_DETAIL_BYTES)
}

fn result(value: &Value) -> Vec<Item> {
    let is_error = value["is_error"].as_bool().unwrap_or(false)
        || value["subtype"]
            .as_str()
            .is_some_and(|subtype| subtype.starts_with("error"));

    let text = match value["result"].as_str().map(str::trim) {
        Some(text) if !text.is_empty() => text.to_owned(),
        _ => match value["subtype"].as_str() {
            Some(subtype) if is_error => format!("Claude Code ended with {subtype}"),
            _ => String::new(),
        },
    };

    let mut items = Vec::new();

    if let Some(usage) = usage(value) {
        items.push(Item::Event(usage));
    }

    items.push(Item::Finished(Finished {
        is_error,
        text: cut(&text, MAX_SUMMARY_BYTES),
    }));

    items
}

/// The usage of the whole run. Input counts every kind of input token (fresh, cache writes and cache reads).
fn usage(value: &Value) -> Option<JobEvent> {
    let usage = value.get("usage").filter(|usage| usage.is_object())?;
    let count = |name: &str| usage[name].as_u64().unwrap_or(0);

    Some(JobEvent::Usage {
        input_tokens: count("input_tokens") + count("cache_creation_input_tokens") + count("cache_read_input_tokens"),
        output_tokens: count("output_tokens"),
        cost_usd: value["total_cost_usd"].as_f64(),
        turns: value["num_turns"].as_u64(),
        duration_ms: value["duration_ms"].as_u64(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse_json(value: &Value) -> Vec<Item> {
        parse(&value.to_string())
    }

    #[test]
    fn init_becomes_progress() {
        let items = parse_json(&json!({ "type": "system", "subtype": "init", "model": "claude-opus", "tools": [] }));

        assert_eq!(
            items,
            [Item::Event(JobEvent::Progress {
                text: "Claude Code started with claude-opus".to_owned()
            })]
        );
    }

    #[test]
    fn other_system_lines_are_ignored() {
        assert!(parse_json(&json!({ "type": "system", "subtype": "hook_started" })).is_empty());
    }

    #[test]
    fn assistant_text_and_tool_calls_become_events_in_order() {
        let items = parse_json(&json!({
            "type": "assistant",
            "message": { "content": [
                { "type": "thinking", "thinking": "hmm" },
                { "type": "text", "text": "  Looking at the repo.  " },
                { "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "git status", "description": "x" } },
                { "type": "tool_use", "id": "t2", "name": "Edit", "input": { "file_path": "src/lib.rs", "old_string": "a" } },
                { "type": "tool_use", "id": "t3", "name": "Custom", "input": { "a": 1 } },
                { "type": "text", "text": "   " }
            ] }
        }));

        assert_eq!(
            items,
            [
                Item::Event(JobEvent::Message {
                    text: "Looking at the repo.".to_owned()
                }),
                Item::Event(JobEvent::Tool {
                    name: "Bash".to_owned(),
                    detail: "git status".to_owned()
                }),
                Item::Event(JobEvent::Tool {
                    name: "Edit".to_owned(),
                    detail: "src/lib.rs".to_owned()
                }),
                Item::Event(JobEvent::Tool {
                    name: "Custom".to_owned(),
                    detail: "{\"a\":1}".to_owned()
                }),
            ]
        );
    }

    #[test]
    fn tool_results_and_unknown_types_are_ignored() {
        assert!(
            parse_json(&json!({ "type": "user", "message": { "content": [{ "type": "tool_result" }] } })).is_empty()
        );
        assert!(parse_json(&json!({ "type": "stream_event", "event": {} })).is_empty());
        assert!(parse("not json").is_empty());
        assert!(parse("[1, 2]").is_empty());
        assert!(parse("").is_empty());
    }

    #[test]
    fn long_text_and_tool_details_are_capped() {
        let items = parse_json(&json!({
            "type": "assistant",
            "message": { "content": [
                { "type": "text", "text": "a".repeat(20_000) },
                { "type": "tool_use", "name": "Bash", "input": { "command": "b".repeat(2_000) } }
            ] }
        }));

        let [
            Item::Event(JobEvent::Message { text }),
            Item::Event(JobEvent::Tool { detail, .. }),
        ] = &items[..]
        else {
            panic!("unexpected items: {items:?}");
        };

        assert!(text.len() <= MAX_TEXT_BYTES);
        assert!(detail.len() <= MAX_DETAIL_BYTES);
    }

    #[test]
    fn a_successful_result_is_usage_then_finished() {
        let items = parse_json(&json!({
            "type": "result", "subtype": "success", "is_error": false, "result": "All done.",
            "duration_ms": 1200, "num_turns": 3, "total_cost_usd": 0.25,
            "usage": { "input_tokens": 10, "cache_creation_input_tokens": 5, "cache_read_input_tokens": 100, "output_tokens": 20 }
        }));

        assert_eq!(
            items,
            [
                Item::Event(JobEvent::Usage {
                    input_tokens: 115,
                    output_tokens: 20,
                    cost_usd: Some(0.25),
                    turns: Some(3),
                    duration_ms: Some(1200)
                }),
                Item::Finished(Finished {
                    is_error: false,
                    text: "All done.".to_owned()
                }),
            ]
        );
    }

    #[test]
    fn an_error_result_without_text_names_its_subtype() {
        let items = parse_json(&json!({ "type": "result", "subtype": "error_max_turns", "is_error": true }));

        assert_eq!(
            items,
            [Item::Finished(Finished {
                is_error: true,
                text: "Claude Code ended with error_max_turns".to_owned()
            })]
        );
    }

    #[test]
    fn the_summary_is_capped() {
        let items = parse_json(&json!({ "type": "result", "subtype": "success", "result": "s".repeat(10_000) }));

        let [Item::Finished(finished)] = &items[..] else {
            panic!("unexpected items: {items:?}");
        };

        assert!(finished.text.len() <= MAX_SUMMARY_BYTES);
    }

    /// A sanitized transcript of the real run of 2026-12-07 (Claude Code 2.1.337, haiku, a dev job that made
    /// `HELLO.md` and committed it on `kanban/1`): one JSON object per line, as `--output-format stream-json`
    /// prints it. Kept as a fixture so the parser is checked against the real shapes, not only synthetic ones.
    const TRANSCRIPT: &str = include_str!("../tests/fixtures/claude-stream-json.txt");

    #[test]
    fn a_real_transcript_parses_line_by_line_into_the_expected_events() {
        let lines: Vec<&str> = TRANSCRIPT.lines().filter(|line| !line.trim().is_empty()).collect();

        // Every line is one JSON object.
        for line in &lines {
            assert!(
                serde_json::from_str::<Value>(line).is_ok(),
                "not one JSON object: {line}"
            );
        }

        let items: Vec<Item> = lines.iter().flat_map(|line| parse(line)).collect();

        assert_eq!(
            items,
            [
                Item::Event(JobEvent::Progress {
                    text: "Claude Code started with claude-haiku-4-5".to_owned()
                }),
                Item::Event(JobEvent::Message {
                    text: "I'll create HELLO.md and commit it on the job branch.".to_owned()
                }),
                Item::Event(JobEvent::Tool {
                    name: "Write".to_owned(),
                    detail: "/work/job-1-1765/HELLO.md".to_owned()
                }),
                Item::Event(JobEvent::Tool {
                    name: "Bash".to_owned(),
                    detail: "git add HELLO.md && git commit -m \"Add HELLO.md\n\nGenerated by Mistral Vibe.\nCo-Authored-By: Mistral Vibe <vibe@mistral.ai>\"".to_owned()
                }),
                Item::Event(JobEvent::Message {
                    text: "Done — HELLO.md is committed on kanban/1.".to_owned()
                }),
                Item::Event(JobEvent::Usage {
                    input_tokens: 900 + 4200 + 15000,
                    output_tokens: 120,
                    cost_usd: Some(0.006),
                    turns: Some(3),
                    duration_ms: Some(9800),
                }),
                Item::Finished(Finished {
                    is_error: false,
                    text: "Created HELLO.md and committed it on kanban/1 with both trailers.".to_owned()
                }),
            ]
        );
    }
}
