//! What this runner offers, and the check that a job asks for nothing else.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use harness_useful_kanban_protocol::{Capabilities, CliInfo, Harness, JobStart, RuntimeKind};
use tokio::process::Command;
use tokio::time::timeout;

use crate::claude::{self, Floor};
use crate::docker;
use crate::env::{Vars, child_env};

/// How long an agent CLI version check may take.
const VERSION_WAIT: Duration = Duration::from_secs(10);

/// The jobs this runner runs at once when started without `--slots`.
pub const DEFAULT_SLOTS: u32 = 1;

/// The most jobs one runner runs at once.
pub const MAX_SLOTS: u32 = 16;

/// What the runner offers: the CLIs it found and the places it can run jobs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offers {
    /// What this runner calls itself on the board (`--id`); sent in the hello.
    pub id: Option<String>,
    pub capabilities: Capabilities,
}

impl Offers {
    /// Asks each agent CLI for its version and `docker` for its server version. A CLI or runtime that is not there is
    /// simply not offered. `slots` is how many jobs this runner takes at once.
    pub async fn detect(
        claude: &Path,
        codex: &Path,
        docker_path: &Path,
        env: &Vars,
        slots: u32,
        labels: Vec<String>,
        id: Option<String>,
    ) -> Self {
        let mut clis = Vec::new();
        for (harness, path) in [(Harness::Claude, claude), (Harness::Codex, codex)] {
            if let Some(version) = cli_version(path, env).await {
                clis.push(CliInfo {
                    name: harness.to_string(),
                    version,
                    logged_in: false,
                });
            }
        }

        let mut runtimes = vec![RuntimeKind::Process];

        if docker::version(docker_path, env).await.is_some() {
            runtimes.push(RuntimeKind::Docker);
        }

        Self {
            id,
            capabilities: Capabilities {
                clis,
                labels,
                slots,
                runtimes,
            },
        }
    }

    pub fn offers_claude(&self) -> bool {
        self.capabilities
            .clis
            .iter()
            .any(|cli| cli.name == Harness::Claude.as_str())
    }

    /// Why this runner cannot run `start`, if it cannot: a CLI or runtime it does not offer, or an agent
    /// configuration that asks for more than the machine owner's `floor` allows.
    pub fn refusal(&self, start: &JobStart, floor: &Floor) -> Option<String> {
        let harness = start.harness.as_str();

        if !self.capabilities.clis.iter().any(|cli| cli.name == harness) {
            return Some(format!("this runner does not offer {harness}"));
        }

        let runtime = start.runtime.kind();

        if !self.capabilities.runtimes.contains(&runtime) {
            return Some(format!("this runner does not offer {runtime}"));
        }

        if start.harness == Harness::Codex {
            return crate::codex::args(start).err();
        }

        if start.harness == Harness::Claude
            && let Err(error) = claude::check(start, floor)
        {
            return Some(error.to_string());
        }

        None
    }
}

/// The version `claude --version` prints (`2.1.337 (Claude Code)` gives `2.1.337`), or None when it cannot run.
async fn cli_version(program: &Path, env: &Vars) -> Option<String> {
    let mut command = Command::new(program);
    let mut probe_env = child_env(env);
    probe_env.retain(|(name, _)| !crate::env::claude_credential(name));

    command
        .arg("--version")
        .env_clear()
        .envs(probe_env)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let output = timeout(VERSION_WAIT, command.output()).await.ok()?.ok()?;

    if !output.status.success() {
        return None;
    }

    String::from_utf8_lossy(&output.stdout)
        .trim_start()
        .trim_start_matches("codex-cli ")
        .split_whitespace()
        .next()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use harness_useful_kanban_protocol::{AgentConfig, Limits, Role, Runtime, TicketBrief};

    use super::*;

    fn offers(claude: bool) -> Offers {
        offers_with(claude, false)
    }

    fn offers_with(claude: bool, docker: bool) -> Offers {
        Offers {
            id: None,
            capabilities: Capabilities {
                clis: if claude {
                    vec![CliInfo {
                        name: "claude".to_owned(),
                        version: "2.1.337".to_owned(),
                        logged_in: false,
                    }]
                } else {
                    Vec::new()
                },
                labels: Vec::new(),
                slots: DEFAULT_SLOTS,
                runtimes: if docker {
                    vec![RuntimeKind::Process, RuntimeKind::Docker]
                } else {
                    vec![RuntimeKind::Process]
                },
            },
        }
    }

    fn start(harness: Harness, runtime: Runtime) -> JobStart {
        JobStart {
            job_id: 1,
            key: "#1/dev/r1".to_owned(),
            ticket: TicketBrief {
                id: 1,
                title: "t".to_owned(),
                description: String::new(),
            },
            role: Role::Backend,
            harness,
            model: None,
            effort: None,
            runtime,
            agent: AgentConfig::default(),
            repo: "/work/app".to_owned(),
            base_ref: "main".to_owned(),
            clone: None,
            branch: "kanban/1".to_owned(),
            env: std::collections::BTreeMap::new(),
            limits: Limits::default(),
            mcp_token: String::new(),
        }
    }

    #[test]
    fn codex_uses_role_sandbox_on_host_and_board_token_by_reference() {
        let mut job = start(Harness::Codex, Runtime::Process);
        job.mcp_token = "secret-job-token".into();
        let mut args = crate::codex::args(&job).unwrap();
        assert!(args.iter().any(|a| a == "workspace-write"));
        crate::codex::add_board(&mut args, &job, "http://localhost:4327");
        let command = args.join(" ");
        assert!(command.contains("HARNESS_KANBAN_JOB_TOKEN"));
        assert!(!command.contains(&job.mcp_token));
        assert!(command.ends_with(" -"));
        job.role = Role::Reviewer;
        assert!(crate::codex::args(&job).unwrap().iter().any(|a| a == "read-only"));
        job.limits.max_cost_usd = Some(0.5);
        assert!(crate::codex::args(&job).is_err());
    }

    #[test]
    fn a_claude_process_job_is_accepted_when_claude_is_offered() {
        assert_eq!(
            offers(true).refusal(&start(Harness::Claude, Runtime::Process), &Floor::default()),
            None
        );
    }

    #[test]
    fn another_harness_is_refused_by_name() {
        assert_eq!(
            offers(true)
                .refusal(&start(Harness::Codex, Runtime::Process), &Floor::default())
                .as_deref(),
            Some("this runner does not offer codex")
        );
    }

    #[test]
    fn docker_is_refused_by_name() {
        let docker = Runtime::Docker {
            image: "rust:1".to_owned(),
        };

        assert_eq!(
            offers(true)
                .refusal(&start(Harness::Claude, docker), &Floor::default())
                .as_deref(),
            Some("this runner does not offer docker")
        );
    }

    #[test]
    fn a_runner_that_found_docker_takes_a_docker_job() {
        let docker = Runtime::Docker {
            image: "rust:1".to_owned(),
        };

        assert_eq!(
            offers_with(true, true).refusal(&start(Harness::Claude, docker), &Floor::default()),
            None
        );
        // A process job is still taken too.
        assert_eq!(
            offers_with(true, true).refusal(&start(Harness::Claude, Runtime::Process), &Floor::default()),
            None
        );
    }

    #[test]
    fn claude_is_refused_when_it_was_not_found() {
        assert_eq!(
            offers(false)
                .refusal(&start(Harness::Claude, Runtime::Process), &Floor::default())
                .as_deref(),
            Some("this runner does not offer claude")
        );
    }

    #[test]
    fn a_job_that_asks_past_the_floor_is_refused_like_an_offered_cli() {
        let mut job = start(Harness::Claude, Runtime::Process);
        job.agent.permission_mode = Some("bypassPermissions".to_owned());

        assert_eq!(
            offers(true).refusal(&job, &Floor::default()).as_deref(),
            Some(
                "the permission mode bypassPermissions switches every check off; start the runner with --allow-bypass to allow it"
            )
        );
        assert_eq!(offers(true).refusal(&job, &Floor { allow_bypass: true }), None);

        let mut bad = start(Harness::Claude, Runtime::Process);
        bad.agent.allowed_tools = vec!["--dangerously-skip-permissions".to_owned()];
        assert!(offers(true).refusal(&bad, &Floor { allow_bypass: true }).is_some());
    }
}
