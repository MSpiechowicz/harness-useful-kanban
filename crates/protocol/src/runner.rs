//! The messages the daemon and a runner exchange over the `/runner` WebSocket, one JSON object per text frame.
//!
//! Both enums are tagged by `type` in snake case. The runner opens with `hello`; the daemon answers `welcome` or
//! `refusal`, and from then on sends `start` and `cancel` while the runner sends `event`, `done`, `error` and (from
//! protocol 1.1) `capabilities`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::agent::AgentConfig;
use crate::handshake::{Capabilities, DaemonWelcome, Refusal, RunnerHello};
use crate::harness::{Effort, Harness, Runtime};
use crate::role::Role;

/// What a runner sends to the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunnerMessage {
    /// The first frame: who the runner is and what it offers.
    Hello(RunnerHello),
    /// Something the job's agent did.
    Event { job_id: i64, event: JobEvent },
    /// The job finished on `branch`, which now points at `head`; `summary` is the agent's closing words.
    /// `usage` is what the whole run cost, when the CLI reports it; additive, so an older peer sends none.
    Done {
        job_id: i64,
        branch: String,
        head: String,
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Usage>,
    },
    /// The job failed, or the runner cannot run it.
    Error { job_id: i64, message: String },
    /// What the runner offers changed since its hello (a CLI or docker came or went); replaces the hello's
    /// capabilities. Added in protocol 1.1: a runner sends it only to a daemon whose welcome says minor 1 or later.
    Capabilities { capabilities: Capabilities },
}

/// What the daemon sends to a runner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonMessage {
    /// The runner is accepted.
    Welcome(DaemonWelcome),
    /// The runner is not accepted; the daemon closes the socket after this.
    Refusal(Refusal),
    /// Run this job.
    Start(Box<JobStart>),
    /// Stop this job and everything it started.
    Cancel { job_id: i64 },
}

/// The ticket a job works on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketBrief {
    pub id: i64,
    pub title: String,
    pub description: String,
}

/// What bounds a job: wall-clock, and optionally what the agent may cost. Additive: an older peer that does
/// not know `max_cost_usd` sends and reads just the timeout.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
}

fn default_timeout_secs() -> u64 {
    Limits::DEFAULT_TIMEOUT_SECS
}

impl Limits {
    /// The default timeout: half an hour.
    pub const DEFAULT_TIMEOUT_SECS: u64 = 1800;
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout_secs: Self::DEFAULT_TIMEOUT_SECS,
            max_cost_usd: None,
        }
    }
}

/// Everything a runner needs to run one job; it holds no per-role knowledge of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobStart {
    pub job_id: i64,
    /// The job's key as text, like `#12/dev/r1`.
    pub key: String,
    pub ticket: TicketBrief,
    pub role: Role,
    pub harness: Harness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    pub runtime: Runtime,
    /// What the role's agent may do and is asked to do, beyond the harness's safe defaults; omitted when the client
    /// set nothing and the defaults apply.
    #[serde(default, skip_serializing_if = "AgentConfig::is_default")]
    pub agent: AgentConfig,
    /// The repository the job works in, an absolute path on the runner's machine. Empty when [`JobStart::clone`] is
    /// set: the runner then works in its own clone.
    pub repo: String,
    /// The ref the job's branch starts from when it does not exist yet. With [`JobStart::clone`] the runner starts
    /// from the remote's base branch instead.
    pub base_ref: String,
    /// The forge repository the runner clones, fetches and pushes the job's branch to, for a project with no local
    /// checkout. None: `repo` is a local path and nothing is pushed. Additive: an older daemon sends none, and an
    /// older runner ignores it (and fails the job on the empty `repo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone: Option<RepoClone>,
    pub branch: String,
    /// The secret references the job's agent gets, as environment variable name to reference (design 9):
    /// `DATABASE_URL = "op://Dev/app-db/url"`. References only, never values — the runner resolves them with its
    /// own provider access. Empty when the role declares none (and an older daemon sends `env_refs` instead,
    /// which is ignored).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    pub limits: Limits,
    /// The job's scoped MCP token, minted when the job was claimed; the agent passes it as the bearer token to the
    /// board's MCP server, which then sees only this job's task_* tools. Empty when there is none (an older daemon
    /// sends none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mcp_token: String,
}

/// A forge repository the runner keeps its own clone of (one per `key`, reused across jobs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoClone {
    /// The `https://` URL to clone, fetch and push, with no credentials in it.
    pub url: String,
    /// A stable name for the runner's cached clone, like `github.com/owner/repo`: lowercase letters, digits, `.`,
    /// `-`, `_` and `/` separators, no `..`.
    pub key: String,
    /// The branch jobs start from on the remote, like `main`.
    pub base_branch: String,
    /// A secret reference (`env://NAME`) to the forge token, resolved by the runner with its own access; empty for a
    /// public repository that is only read.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token: String,
    /// The user name the token goes with in HTTP basic auth (`x-access-token` for GitHub, `oauth2` for GitLab).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token_user: String,
    /// Push the job's branch to the remote when the job ends with a commit.
    #[serde(default)]
    pub push: bool,
}

/// What a whole run cost, as the CLI reports it (design 12: tokens, money, duration land in the activity log).
/// Input counts every kind of input token (fresh, cache writes and cache reads).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

impl JobEvent {
    /// The usage of a `Usage` event, when this is one.
    pub fn as_usage(&self) -> Option<Usage> {
        match self {
            Self::Usage {
                input_tokens,
                output_tokens,
                cost_usd,
                turns,
                duration_ms,
            } => Some(Usage {
                input_tokens: *input_tokens,
                output_tokens: *output_tokens,
                cost_usd: *cost_usd,
                turns: *turns,
                duration_ms: *duration_ms,
            }),
            _ => None,
        }
    }
}

/// One thing a job's agent did, as the board shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JobEvent {
    Progress {
        text: String,
    },
    Tool {
        name: String,
        detail: String,
    },
    Message {
        text: String,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost_usd: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turns: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    Ask {
        question: String,
    },
}

impl JobEvent {
    /// The `kind` the daemon stores the event under.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Progress { .. } => "progress",
            Self::Tool { .. } => "tool",
            Self::Message { .. } => "message",
            Self::Usage { .. } => "usage",
            Self::Ask { .. } => "ask",
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn limits_are_additive_over_the_wire() {
        // An older peer sends only the timeout; a newer one adds the cost budget.
        let old: Limits = serde_json::from_str(r#"{"timeout_secs": 60}"#).unwrap();
        assert_eq!(
            old,
            Limits {
                timeout_secs: 60,
                max_cost_usd: None
            }
        );
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"timeout_secs":60}"#);

        let with_cost = Limits {
            timeout_secs: 60,
            max_cost_usd: Some(0.5),
        };
        let back: Limits = serde_json::from_str(&serde_json::to_string(&with_cost).unwrap()).unwrap();

        assert_eq!(back, with_cost);
    }

    use serde_json::{Value, json};

    use super::*;
    use crate::handshake::{Capabilities, CliInfo};
    use crate::harness::RuntimeKind;
    use crate::version::PROTOCOL_VERSION;

    fn start() -> JobStart {
        JobStart {
            job_id: 7,
            key: "#12/dev/r1".to_owned(),
            ticket: TicketBrief {
                id: 12,
                title: "Add a login page".to_owned(),
                description: "With a form.".to_owned(),
            },
            role: Role::Backend,
            harness: Harness::Claude,
            model: Some("opus".to_owned()),
            effort: Some(Effort::High),
            runtime: Runtime::Process,
            agent: AgentConfig::default(),
            repo: "/work/app".to_owned(),
            base_ref: "HEAD".to_owned(),
            clone: None,
            branch: "kanban/12".to_owned(),
            env: BTreeMap::new(),
            limits: Limits::default(),
            mcp_token: String::new(),
        }
    }

    fn round_trip<T>(value: &T) -> Value
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_value(value).unwrap();
        let back: T = serde_json::from_value(json.clone()).unwrap();

        assert_eq!(&back, value);

        json
    }

    #[test]
    fn start_is_one_flat_object_tagged_by_type() {
        let json = round_trip(&DaemonMessage::Start(Box::new(start())));

        assert_eq!(
            json,
            json!({
                "type": "start",
                "job_id": 7,
                "key": "#12/dev/r1",
                "ticket": { "id": 12, "title": "Add a login page", "description": "With a form." },
                "role": "backend",
                "harness": "claude",
                "model": "opus",
                "effort": "high",
                "runtime": { "kind": "process" },
                "repo": "/work/app",
                "base_ref": "HEAD",
                "branch": "kanban/12",
                "limits": { "timeout_secs": 1800 }
            })
        );
    }

    #[test]
    fn start_without_model_or_effort_omits_them_and_reads_back() {
        let mut job = start();
        job.model = None;
        job.effort = None;
        job.runtime = Runtime::Docker {
            image: "rust:1".to_owned(),
        };

        let json = round_trip(&job);

        assert!(json.get("model").is_none());
        assert!(json.get("effort").is_none());
        assert_eq!(json["runtime"], json!({ "kind": "docker", "image": "rust:1" }));
    }

    #[test]
    fn a_default_agent_config_is_omitted_and_a_start_without_it_reads_back() {
        let json = round_trip(&start());

        assert!(json.get("agent").is_none());

        // A daemon that predates the field sends no `agent`; it reads back as the default.
        let mut without = json.clone();
        without.as_object_mut().unwrap().remove("agent");
        let back: JobStart = serde_json::from_value(without).unwrap();

        assert_eq!(back.agent, AgentConfig::default());
    }

    #[test]
    fn a_start_with_an_agent_config_carries_it() {
        let mut job = start();
        job.agent = AgentConfig {
            permission_mode: Some("dontAsk".to_owned()),
            allowed_tools: vec!["Bash(cargo test:*)".to_owned()],
            disallowed_tools: vec!["Bash(git push:*)".to_owned()],
            claude_md: true,
            prompt: Some("Run the tests.".to_owned()),
            ..AgentConfig::default()
        };

        let json = round_trip(&job);

        assert_eq!(
            json["agent"],
            json!({
                "permission_mode": "dontAsk",
                "allowed_tools": ["Bash(cargo test:*)"],
                "disallowed_tools": ["Bash(git push:*)"],
                "claude_md": true,
                "prompt": "Run the tests."
            })
        );
    }

    #[test]
    fn the_secret_references_round_trip_and_an_older_daemon_with_env_refs_still_reads_back() {
        // An empty env is omitted entirely, like the other defaults.
        let json = round_trip(&start());
        assert!(json.get("env").is_none());

        let mut job = start();
        job.env = BTreeMap::from([("DATABASE_URL".to_owned(), "op://Dev/app-db/url".to_owned())]);

        let json = round_trip(&job);
        assert_eq!(json["env"], json!({ "DATABASE_URL": "op://Dev/app-db/url" }));

        // A daemon that predates the map sends `env_refs: []`; it is ignored and reads back as empty.
        let mut old = json.clone();
        old.as_object_mut().unwrap().remove("env");
        old["env_refs"] = json!([]);
        let back: JobStart = serde_json::from_value(old).unwrap();

        assert!(back.env.is_empty());
    }

    #[test]
    fn the_mcp_token_round_trips_and_an_older_daemon_without_it_reads_back_empty() {
        let mut job = start();
        job.mcp_token = "abc123".to_owned();

        let json = round_trip(&job);

        assert_eq!(json["mcp_token"], json!("abc123"));

        // A daemon that predates the field sends no `mcp_token`; it reads back as none.
        let mut without = json.clone();
        without.as_object_mut().unwrap().remove("mcp_token");
        let back: JobStart = serde_json::from_value(without).unwrap();

        assert_eq!(back.mcp_token, "");

        // And a start with no token omits the field entirely.
        assert!(round_trip(&start()).get("mcp_token").is_none());
    }

    #[test]
    fn every_daemon_message_round_trips() {
        round_trip(&DaemonMessage::Welcome(DaemonWelcome {
            protocol: PROTOCOL_VERSION,
            daemon_version: "0.1.0".to_owned(),
        }));
        round_trip(&DaemonMessage::Refusal(Refusal {
            runner_protocol: PROTOCOL_VERSION,
            daemon_accepts: PROTOCOL_VERSION,
            daemon_version: "0.1.0".to_owned(),
            message: "Update the runner.".to_owned(),
        }));

        assert_eq!(
            round_trip(&DaemonMessage::Cancel { job_id: 7 }),
            json!({ "type": "cancel", "job_id": 7 })
        );
    }

    #[test]
    fn every_runner_message_round_trips() {
        let hello = RunnerMessage::Hello(RunnerHello {
            protocol: PROTOCOL_VERSION,
            runner_version: "0.1.0".to_owned(),
            id: None,
            capabilities: Capabilities {
                clis: vec![CliInfo {
                    name: "claude".to_owned(),
                    version: "2.1.337".to_owned(),
                    logged_in: true,
                }],
                labels: Vec::new(),
                slots: 1,
                runtimes: vec![RuntimeKind::Process],
            },
        });
        let hello = round_trip(&hello);

        assert_eq!(hello["type"], "hello");
        assert_eq!(hello["protocol"], json!({ "major": 1, "minor": 1 }));
        assert_eq!(hello["capabilities"]["runtimes"], json!(["process"]));
        assert!(hello.get("id").is_none(), "an unset id is left out: {hello}");

        // An id rides along when the runner has one.
        let named = RunnerMessage::Hello(RunnerHello {
            protocol: PROTOCOL_VERSION,
            runner_version: "0.1.0".to_owned(),
            id: Some("gpu-box".to_owned()),
            capabilities: Capabilities {
                clis: Vec::new(),
                labels: Vec::new(),
                slots: 1,
                runtimes: vec![RuntimeKind::Process],
            },
        });
        let named = round_trip(&named);
        assert_eq!(named["id"], "gpu-box");

        assert_eq!(
            round_trip(&RunnerMessage::Done {
                job_id: 7,
                branch: "kanban/12".to_owned(),
                head: "abc123".to_owned(),
                summary: "Done.".to_owned(),
                usage: None,
            }),
            json!({ "type": "done", "job_id": 7, "branch": "kanban/12", "head": "abc123", "summary": "Done." })
        );
        // The usage rides along when the CLI reports it, and is left out when it does not.
        assert_eq!(
            round_trip(&RunnerMessage::Done {
                job_id: 7,
                branch: "kanban/12".to_owned(),
                head: "abc123".to_owned(),
                summary: "Done.".to_owned(),
                usage: Some(Usage {
                    input_tokens: 10,
                    output_tokens: 2,
                    cost_usd: Some(0.25),
                    turns: Some(3),
                    duration_ms: Some(1200),
                }),
            }),
            json!({
                "type": "done", "job_id": 7, "branch": "kanban/12", "head": "abc123", "summary": "Done.",
                "usage": { "input_tokens": 10, "output_tokens": 2, "cost_usd": 0.25, "turns": 3, "duration_ms": 1200 }
            })
        );
        assert_eq!(
            round_trip(&RunnerMessage::Error {
                job_id: 7,
                message: "boom".to_owned(),
            }),
            json!({ "type": "error", "job_id": 7, "message": "boom" })
        );
        assert_eq!(
            round_trip(&RunnerMessage::Capabilities {
                capabilities: Capabilities {
                    clis: Vec::new(),
                    labels: vec!["gpu".to_owned()],
                    slots: 2,
                    runtimes: vec![RuntimeKind::Process, RuntimeKind::Docker],
                },
            }),
            json!({
                "type": "capabilities",
                "capabilities": { "clis": [], "labels": ["gpu"], "slots": 2, "runtimes": ["process", "docker"] }
            })
        );
    }

    #[test]
    fn events_round_trip_with_their_kind() {
        let events = [
            JobEvent::Progress {
                text: "started".to_owned(),
            },
            JobEvent::Tool {
                name: "Bash".to_owned(),
                detail: "git status".to_owned(),
            },
            JobEvent::Message {
                text: "hello".to_owned(),
            },
            JobEvent::Usage {
                input_tokens: 10,
                output_tokens: 20,
                cost_usd: Some(0.5),
                turns: Some(3),
                duration_ms: Some(1200),
            },
            JobEvent::Usage {
                input_tokens: 1,
                output_tokens: 2,
                cost_usd: None,
                turns: None,
                duration_ms: None,
            },
            JobEvent::Ask {
                question: "which?".to_owned(),
            },
        ];

        for event in events {
            let json = round_trip(&RunnerMessage::Event {
                job_id: 7,
                event: event.clone(),
            });

            assert_eq!(json["type"], "event");
            assert_eq!(json["event"]["type"], event.kind());
        }

        assert_eq!(
            round_trip(&JobEvent::Usage {
                input_tokens: 1,
                output_tokens: 2,
                cost_usd: None,
                turns: None,
                duration_ms: None,
            }),
            json!({ "type": "usage", "input_tokens": 1, "output_tokens": 2 })
        );
    }

    #[test]
    fn a_hello_without_runtimes_offers_process() {
        let hello = json!({
            "protocol": { "major": 1, "minor": 0 },
            "runner_version": "0.1.0",
            "capabilities": { "clis": [], "labels": [], "slots": 1 }
        });

        let hello: RunnerHello = serde_json::from_value(hello).unwrap();

        assert_eq!(hello.capabilities.runtimes, vec![RuntimeKind::Process]);
    }

    #[test]
    fn an_unknown_message_type_is_an_error() {
        assert!(serde_json::from_value::<RunnerMessage>(json!({ "type": "reboot" })).is_err());
        assert!(serde_json::from_value::<DaemonMessage>(json!({ "type": "reboot" })).is_err());
    }
}
