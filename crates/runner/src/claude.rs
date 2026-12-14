//! The Claude Code adapter: the command line a job runs with, and the prompt it is given on stdin.
//!
//! The flags are the ones `claude --help` shows for Claude Code 2.1.337. What the agent may do beyond the safe
//! defaults comes with the job (`JobStart::agent`, set per role on the board side); what the runner lets it ask for
//! at all is the machine owner's safety floor ([`Floor`]), never the daemon's.

use std::path::Path;

use harness_useful_kanban_protocol::{AgentError, JobStart, Role};

use crate::env::JOB_TOKEN_ENV;

/// The values `claude --permission-mode` accepts.
pub const PERMISSION_MODES: [&str; 6] = ["acceptEdits", "auto", "bypassPermissions", "manual", "dontAsk", "plan"];

/// The mode of the roles that write code, unless the runner says otherwise.
const EDIT_MODE: &str = "acceptEdits";

/// The mode of the roles that only read: reads and read-only commands run, every edit asks, and asking is denied.
const READ_ONLY_MODE: &str = "manual";

/// The only mode that switches the permission checks off.
const BYPASS_MODE: &str = "bypassPermissions";

/// What a writing role may run besides editing files: the local git commands that change the worktree. No push, no
/// config. Not `log`, `diff` and `show`: `git log --output=<path>` writes any file the agent can reach, and the agent
/// reads history and diffs with its Read and Grep tools. None of these has an option that writes outside the worktree
/// (`status` has none, `commit` only reads files with `-F` and `--template`, `add`, `rm`, `mv` and `restore` change the
/// worktree and index). This is a convenience, not containment.
const GIT_ALLOWLIST: [&str; 6] = [
    "Bash(git status:*)",
    "Bash(git add:*)",
    "Bash(git commit:*)",
    "Bash(git restore:*)",
    "Bash(git rm:*)",
    "Bash(git mv:*)",
];

/// The tools a read-only role may not use at all, on top of the mode that already denies what would ask.
const EDIT_TOOLS: [&str; 3] = ["Edit", "Write", "NotebookEdit"];

/// A job loads no settings files at all. A `.claude/settings.json` or `.claude/settings.local.json` in the repository,
/// which an earlier job may have committed on the branch, could grant permissions or hooks to the next; the user's own
/// settings would hand the job their allow rules, hooks and plugins. The login is not a setting and still works.
const SETTING_SOURCES: &str = "";

const SETTINGS: &str = r#"{"attribution":{"commit":"","pr":""}}"#;

/// Safe mode also disables explicitly supplied MCP servers in Claude Code 2.1.346.
/// Keep settings sources empty and restrict customizations separately for MCP jobs.
const MCP_SETTINGS: &str = r#"{"attribution":{"commit":"","pr":""},"disableAllHooks":true,"autoMemoryEnabled":false,"claudeMdExcludes":["**/*","/**/*"]}"#;

/// Why a job's agent configuration is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PermissionError {
    #[error(
        "unknown permission mode `{0}`; claude accepts acceptEdits, auto, bypassPermissions, manual, dontAsk, plan"
    )]
    UnknownMode(String),

    #[error(
        "the permission mode bypassPermissions switches every check off; start the runner with --allow-bypass to allow it"
    )]
    BypassNotAllowed,

    #[error("the job's agent configuration is invalid: {0}")]
    Config(#[from] AgentError),

    #[error("refusing the model name `{0}`")]
    Model(String),
}

/// The runner's hard safety floor, set by the machine owner when the runner starts: the only thing beyond the safe
/// defaults a job may ask for. The env allowlist and the process kill always apply and are not part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Floor {
    /// Allow a job to ask for the `bypassPermissions` permission mode, which switches every check off.
    pub allow_bypass: bool,
}

/// The floor on what `start` asks for: the agent config must be well formed for the role and within what `floor`
/// allows. A job that asks for more is refused, like a CLI the runner does not offer.
pub fn check(start: &JobStart, floor: &Floor) -> Result<(), PermissionError> {
    start.agent.validate(start.role)?;

    mode_of(start, floor).map(|_| ())
}

/// The permission mode the job runs in, after the floor: a writing role's configured mode (or the default), a
/// read-only role always the non-editing one, whatever it asks for.
fn mode_of<'a>(start: &'a JobStart, floor: &Floor) -> Result<&'a str, PermissionError> {
    if !start.role.writes() {
        return Ok(READ_ONLY_MODE);
    }

    let mode = start.agent.permission_mode.as_deref().unwrap_or(EDIT_MODE);

    if !PERMISSION_MODES.contains(&mode) {
        return Err(PermissionError::UnknownMode(mode.to_owned()));
    }

    if mode == BYPASS_MODE && !floor.allow_bypass {
        return Err(PermissionError::BypassNotAllowed);
    }

    Ok(mode)
}

/// The arguments of `claude` for `start`, in the worktree at `worktree`. The prompt is not among them: it goes on
/// stdin.
pub fn args(start: &JobStart, floor: &Floor, worktree: &Path) -> Result<Vec<String>, PermissionError> {
    args_in(start, floor, worktree, worktree)
}

/// Like [`args`], for a job that runs in a container: the worktree is at `host` on the runner's machine — that is
/// where `CLAUDE.md` is looked for — but the agent sees it at `agent_worktree`, so the paths on the command line
/// name `agent_worktree`.
pub fn args_in(
    start: &JobStart,
    floor: &Floor,
    host: &Path,
    agent_worktree: &Path,
) -> Result<Vec<String>, PermissionError> {
    start.agent.validate(start.role)?;
    let mode = mode_of(start, floor)?;

    let mut args: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose"]
        .map(str::to_owned)
        .into();

    if let Some(model) = &start.model {
        if model.is_empty() || model.starts_with('-') {
            return Err(PermissionError::Model(model.clone()));
        }

        args.extend(["--model".to_owned(), model.clone()]);
    }

    if let Some(effort) = start.effort {
        args.extend(["--effort".to_owned(), effort.to_string()]);
    }

    // Nobody answers a permission question in a job: what would ask is denied.
    args.extend([
        "--permission-mode".to_owned(),
        mode.to_owned(),
        "--permission-prompts".to_owned(),
        "none".to_owned(),
    ]);

    if start.role.writes() {
        args.push("--allowedTools".to_owned());
        args.extend(GIT_ALLOWLIST.map(str::to_owned));
        args.extend(start.agent.allowed_tools.iter().cloned());
    }

    // Bash stays for the read-only roles, for the read-only git commands; the editing tools do not.
    let disallowed: Vec<String> = if start.role.writes() {
        start.agent.disallowed_tools.clone()
    } else {
        EDIT_TOOLS
            .map(str::to_owned)
            .into_iter()
            .chain(start.agent.disallowed_tools.iter().cloned())
            .collect()
    };

    if !disallowed.is_empty() {
        args.push("--disallowedTools".to_owned());
        args.extend(disallowed);
    }

    args.extend(["--setting-sources".to_owned(), SETTING_SOURCES.to_owned()]);
    let (mode_flag, settings) = if start.mcp_token.is_empty() && start.agent.mcp_servers.is_empty() {
        ("--safe-mode", SETTINGS)
    } else {
        ("--disable-slash-commands", MCP_SETTINGS)
    };
    args.extend([mode_flag.to_owned(), "--settings".to_owned(), settings.to_owned()]);

    // The job gets exactly the MCP servers its role configured, and no others: `--strict-mcp-config` keeps every
    // other source (the user's own, which may hold the board's token) unloaded.
    args.extend([
        "--strict-mcp-config".to_owned(),
        "--mcp-config".to_owned(),
        mcp_config(start),
    ]);

    // The repository's CLAUDE.md, when the role asks for it: appended as prompt text, never loaded as settings, so
    // it cannot grant permissions or hooks. The file is looked for at its real path on the runner, but the flag
    // names the path the agent sees: the same path for a plain process, `/work/CLAUDE.md` with forward slashes
    // inside a container (whatever the host's separator is — a container path is not a host path).
    if start.agent.claude_md && host.join("CLAUDE.md").is_file() {
        let flag_path = if agent_worktree == host {
            agent_worktree.join("CLAUDE.md").to_string_lossy().into_owned()
        } else {
            let view = agent_worktree
                .to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_owned();

            format!("{view}/CLAUDE.md")
        };

        args.push("--append-system-prompt-file".to_owned());
        args.push(flag_path);
    }

    Ok(args)
}

/// The `--mcp-config` value of a job: its role's MCP servers under `mcpServers`, or an empty map when the role
/// configured none.
fn mcp_config(start: &JobStart) -> String {
    serde_json::to_string(&serde_json::json!({ "mcpServers": start.agent.mcp_servers }))
        .expect("a map of servers serializes")
}

/// The name the board's own MCP server has in a job's `--mcp-config`; its tools are `mcp__harness-kanban-board__*`.
pub const BOARD_SERVER: &str = "harness-kanban-board";

/// Gives a job with a scoped token the board as a real MCP server: an HTTP entry in its `--mcp-config` at
/// `board_url` (the daemon, or the relay for a docker job), sending the token by reference — Claude Code expands
/// `${HARNESS_KANBAN_JOB_TOKEN}` from the agent's environment, so the value is never on the command line — and an
/// `--allowedTools` entry for its tools, since nobody answers a permission question in a job. Through MCP, not
/// `curl`, a tool's image content (a ticket's screenshots) reaches the model as an image. A server of the role's
/// own with the same name is replaced. Nothing changes without a token or without an `--mcp-config`.
pub fn add_board(args: &mut Vec<String>, start: &JobStart, board_url: &str) {
    if start.mcp_token.is_empty() {
        return;
    }

    let Some(at) = args.iter().position(|arg| arg == "--mcp-config") else {
        return;
    };
    let Some(config) = args.get_mut(at + 1) else {
        return;
    };

    let mut value: serde_json::Value =
        serde_json::from_str(config).unwrap_or_else(|_| serde_json::json!({ "mcpServers": {} }));

    if !value["mcpServers"].is_object() {
        value["mcpServers"] = serde_json::json!({});
    }

    value["mcpServers"][BOARD_SERVER] = serde_json::json!({
        "type": "http",
        "url": format!("{}/mcp", board_url.trim_end_matches('/')),
        "headers": { "Authorization": format!("Bearer ${{{JOB_TOKEN_ENV}}}") },
    });
    *config = value.to_string();

    args.splice(
        at + 2..at + 2,
        ["--allowedTools".to_owned(), format!("mcp__{BOARD_SERVER}")],
    );
}

/// The note about the board's MCP server appended to the prompt when the job has a scoped token (design 6):
/// where the server is, and that the token in `HARNESS_KANBAN_JOB_TOKEN` unlocks only this job's task tools.
/// Empty when the daemon sent no token.
pub fn board_note(start: &JobStart, board_url: &str) -> String {
    if start.mcp_token.is_empty() {
        return String::new();
    }

    if start.role == Role::Pm {
        return format!(
            "\nUse the {BOARD_SERVER} MCP board at {board_url}/mcp with the scoped token in ${JOB_TOKEN_ENV}. \
            Pass job = {} to task_get, task_update, pm_spec, pm_route, pm_move, pm_dispatch, pm_answer, pm_note, task_comment, task_ask and task_done. \
            Read attachments with ticket_attachment for ticket = {}. Refresh the briefing with task_get first.\n",
            start.job_id, start.ticket.id
        );
    }

    format!(
        "\nThe board is connected as the MCP server `{BOARD_SERVER}` (at {board_url}/mcp; this job's scoped token is \
         in the ${JOB_TOKEN_ENV} environment variable). Its token may only call this job's task_get, task_update, \
         task_ask, task_comment and task_done (pass job = {}), and ticket_attachment for this ticket (pass ticket = {}): \
         images in the ticket description are `![…](/api/attachments/<id>)` links — read each with ticket_attachment \
         (attachment = <id>) to see the screenshot.\\n\
         Before starting, call task_get for this job. Read the ticket spec, acceptance criteria and route. \
         This response does not include earlier jobs or comments. If essential information is missing or \
         conflicting, use task_ask for one focused clarification and end the turn immediately. \
         Use task_comment to share important decisions or findings before the final handoff.\\n",
        start.job_id, start.ticket.id
    )
}

/// What the agent is asked to do, written for stdin.
pub fn prompt(start: &JobStart) -> String {
    let id = start.ticket.id;
    let key = &start.key;
    let role = start.role;
    let branch = &start.branch;
    let title = &start.ticket.title;

    let description = match start.ticket.description.as_str() {
        "" => "(the ticket has no description)",
        text => text,
    };

    let mut prompt = format!(
        "You are the {role} on a kanban board.\n\n\
         Ticket #{id}: {title}\n\
         Job: {key}\n\
         Branch: {branch} (this directory is a git worktree of it)\n\n\
         {instruction}\n\n\
         Ticket description:\n{description}\n\n\
         Rules:\n\
         - Stay in this directory; do not read or change anything outside it.\n\
         - Never push, and never change git remotes or git configuration.\n",
        instruction = instruction(role),
    );

    if let Some(extra) = &start.agent.prompt {
        prompt.push_str(&format!("\nRole instruction from the squad config:\n{extra}\n"));
    }

    if role.writes() {
        prompt.push_str(&format!(
            "- Put these trailers on every commit message, after a blank line:\n\
             Kanban-Ticket: #{id}\n\
             Kanban-Job: {key}\n"
        ));
    } else {
        prompt.push_str("- Do not edit files and do not make commits.\n");
    }

    prompt.push_str(
        "- Before acting, inspect the relevant code and any supplied plans, decisions and prior findings. \
         Distinguish evidence from assumptions. Stay within your assigned role.\\n\
         - If missing context or conflicting requirements prevent a sound decision, stop and ask the PM \
         for clarification (as PM, flag the decision for the user). If the board is unavailable, include \
         the question in your summary.\\n\
         - Complete your assignment only when you can support the result with evidence. Never claim an \
         unrun check passed. A completed review can still recommend changes.\\n\
         - End with a short handoff using these headings: Outcome (complete or blocked), Evidence \
         (criteria covered, files, commits or checks and results), Open risks, Next action and owner.\\n",
    );

    prompt
}

fn instruction(role: Role) -> &'static str {
    match role {
        Role::Backend => {
            "Implement the server-side changes on this branch. Trace inputs through authorization, validation \
             and storage. Preserve existing contracts unless the ticket requires a change. Verify success and \
             error paths with focused tests, commit your work and report any migration or client impact."
        }
        Role::Frontend => {
            "Implement the user-facing changes on this branch using existing components and API contracts. \
             Cover relevant loading, empty and error states. Check keyboard access, responsive layouts and \
             the main interaction against the acceptance criteria. Commit your work and report what you verified."
        }
        Role::Tester => {
            "Write or extend the tests for the ticket on this branch, then commit them. \
             Map acceptance criteria to repeatable tests, including boundary and failure cases. Run the relevant \
             suite and report commands, results, uncovered criteria and reproduction steps for failures. \
             Never weaken assertions to pass. Change production code only where a test cannot work without it. Warn \
             the reviewer about any such change. \
             End your summary with exactly one line: Verdict: pass or Verdict: changes. \
             Pass the same verdict (pass or changes) to task_done."
        }
        Role::Pm => {
            "Orchestrate one ticket for one trigger. Never edit files. Read the briefing and earlier PM notes first. \
             Treat reports as evidence. Decide and act with the pm_* tools. On intake use pm_move to Spec, write \
             pm_spec and pm_route, then pm_dispatch. The planner, tester and reviewer are mandatory. \
             On review weigh the verdict, failure and findings. Move forward along the route or back to Dev with \
             a reason, then dispatch the next role. Stop at awaiting_approval for human approval. At the round \
             limit re-plan or escalate. Answer squad questions with pm_answer. On EVERY run record a pm_note \
             with the decision, why, what you await and open risks. Only for a decision truly belonging to the \
             user, record the note first, then use task_ask and end the turn. If you cannot act because the board tools are unavailable, report Outcome: blocked on its own line."
        }
        Role::Scout => {
            "Read only. Research the ticket: study the repository and say what already exists, what is unclear, \
             missing or risky, and what a good result looks like. Trace the affected paths and existing tests. \
             Cite files and symbols for each finding and identify questions the planner must resolve."
        }
        Role::Planner => {
            "Read only. Study the ticket, its spec and the repository, then write the plan: the steps, the files, \
             the risks. Map each criterion to an ordered change, its owner and a verification step. \
             Identify dependencies and any migration or rollback needs. Leave implementation to developers."
        }
        Role::Designer => {
            "Read only. Study the ticket and the repository, then propose how it should look and behave. \
             Use existing interface patterns. Describe the user flow, relevant empty and error states, \
             responsive behavior, focus and keyboard navigation. Give the frontend and tester observable checks."
        }
        Role::Reviewer => {
            "Read only. Review the changes on this branch against the ticket, most serious findings first. \
             Compare the diff and tests with each acceptance criterion. Check regressions and missing coverage. \
             Cite file locations, impact and a suggested fix for each issue. Recommend changes or state that \
             no blocking issues were found, noting unverified areas. \
             End your summary with exactly one line: Verdict: pass or Verdict: changes. \
             Pass the same verdict (pass or changes) to task_done."
        }
        Role::SecurityReviewer => {
            "Read only. Review the changes on this branch for security problems — injection, secrets, \
             unsafe deserialization, exposed endpoints — most serious first. Trace changed trust boundaries, \
             authorization and data handling. Report evidence, impact and mitigation for each risk without \
             exposing secrets. Distinguish confirmed issues from uncertainties and state whether any risk \
             blocks release. \
             End your summary with exactly one line: Verdict: pass or Verdict: changes. \
             Pass the same verdict (pass or changes) to task_done."
        }
    }
}

#[cfg(test)]
mod tests {
    use harness_useful_kanban_protocol::{AgentConfig, Effort, Harness, Limits, Role, Runtime, TicketBrief};

    use super::*;

    fn start(role: Role) -> JobStart {
        JobStart {
            job_id: 1,
            key: "#12/dev/r1".to_owned(),
            ticket: TicketBrief {
                id: 12,
                title: "Add a login page".to_owned(),
                description: "With a form.\nAnd a button.".to_owned(),
            },
            role,
            harness: Harness::Claude,
            model: Some("opus".to_owned()),
            effort: Some(Effort::High),
            runtime: Runtime::Process,
            agent: AgentConfig::default(),
            repo: "/work/app".to_owned(),
            base_ref: "main".to_owned(),
            clone: None,
            branch: "kanban/12".to_owned(),
            env: std::collections::BTreeMap::new(),
            limits: Limits::default(),
            mcp_token: String::new(),
        }
    }

    /// The worktree a job would run in; it holds no CLAUDE.md unless a test makes one.
    fn worktree() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn args_of(role: Role) -> Vec<String> {
        args(&start(role), &Floor::default(), worktree().path()).unwrap()
    }

    fn after<'a>(args: &'a [String], flag: &str) -> &'a str {
        let at = args.iter().position(|arg| arg == flag).unwrap();

        &args[at + 1]
    }

    #[test]
    fn the_board_note_names_the_mcp_server_and_the_job_token_only_when_there_is_one() {
        let mut job = start(Role::Backend);

        assert_eq!(board_note(&job, "http://127.0.0.1:4327"), "");

        job.mcp_token = "tok".to_owned();
        let note = board_note(&job, "http://127.0.0.1:4327");

        assert!(note.contains("http://127.0.0.1:4327/mcp"), "{note}");
        assert!(note.contains(&format!("${JOB_TOKEN_ENV}")), "{note}");
        assert!(note.contains(BOARD_SERVER), "{note}");
        assert!(note.contains("pass job = 1"), "{note}");
        assert!(note.contains("Before starting, call task_get"));
        assert!(note.contains("use task_ask"));
        assert!(note.contains("end the turn immediately"));
        assert!(note.contains("ticket_attachment"), "{note}");
    }

    #[test]
    fn a_job_with_a_token_gets_the_board_as_an_http_mcp_server_with_the_token_by_reference() {
        let mut job = start(Role::Backend);
        let floor = Floor::default();
        let dir = std::env::temp_dir();

        // Without a token nothing changes.
        let mut args = args(&job, &floor, &dir).unwrap();
        let before = args.clone();
        add_board(&mut args, &job, "http://127.0.0.1:4327");
        assert_eq!(args, before);

        job.mcp_token = "the-secret-token".to_owned();
        let mut args = super::args(&job, &floor, &dir).unwrap();
        add_board(&mut args, &job, "http://harness-kanban-board:5555/");

        assert!(!args.iter().any(|arg| arg == "--safe-mode"));
        assert!(args.iter().any(|arg| arg == "--disable-slash-commands"));
        assert!(args.iter().any(|arg| arg == "--strict-mcp-config"));
        assert_eq!(after(&args, "--setting-sources"), "");
        assert_eq!(after(&args, "--settings"), MCP_SETTINGS);
        let config: serde_json::Value = serde_json::from_str(after(&args, "--mcp-config")).unwrap();
        assert_eq!(
            config["mcpServers"][BOARD_SERVER],
            serde_json::json!({
                "type": "http",
                "url": "http://harness-kanban-board:5555/mcp",
                "headers": { "Authorization": format!("Bearer ${{{JOB_TOKEN_ENV}}}") },
            })
        );
        // The board's tools are allowed; the token's value is nowhere on the command line.
        let at = args.iter().position(|arg| arg == "--mcp-config").unwrap();
        assert_eq!(args[at + 2], "--allowedTools");
        assert_eq!(args[at + 3], format!("mcp__{BOARD_SERVER}"));
        assert!(!args.iter().any(|arg| arg.contains("the-secret-token")));
    }

    #[test]
    fn a_developer_edits_and_may_run_the_local_git_commands() {
        let args = args_of(Role::Backend);

        assert_eq!(after(&args, "--permission-mode"), "acceptEdits");
        assert_eq!(after(&args, "--allowedTools"), "Bash(git status:*)");
        assert!(args.contains(&"Bash(git commit:*)".to_owned()));
        assert!(!args.iter().any(|arg| arg.contains("git push")));
    }

    /// `git log --output=<path>` (and the same for `diff` and `show`) writes any file the agent can reach.
    #[test]
    fn a_writing_role_may_not_run_the_git_commands_that_can_write_any_file() {
        for role in [Role::Backend, Role::Tester] {
            let args = args_of(role);
            let at = args.iter().position(|arg| arg == "--allowedTools").unwrap();
            let allowed: Vec<&str> = args[at + 1..]
                .iter()
                .take_while(|arg| !arg.starts_with("--"))
                .map(String::as_str)
                .collect();

            assert_eq!(
                allowed,
                [
                    "Bash(git status:*)",
                    "Bash(git add:*)",
                    "Bash(git commit:*)",
                    "Bash(git restore:*)",
                    "Bash(git rm:*)",
                    "Bash(git mv:*)",
                ]
            );
        }
    }

    #[test]
    fn every_job_loads_no_settings_files_and_no_customizations() {
        for role in [Role::Backend, Role::Tester, Role::Pm, Role::Designer, Role::Reviewer] {
            let args = args_of(role);
            assert_eq!(after(&args, "--setting-sources"), "");
            assert!(args.iter().any(|arg| arg == "--safe-mode"), "{role:?}: {args:?}");
            // The one setting the runner sets itself: the built-in attribution trailer is off (verified against
            // Claude Code 2.1.337: --settings applies even with empty setting sources).
            assert_eq!(
                after(&args, "--settings"),
                r#"{"attribution":{"commit":"","pr":""}}"#,
                "{role:?}: {args:?}"
            );
        }
    }

    #[test]
    fn the_stream_format_the_model_and_the_effort_are_passed() {
        let args = args_of(Role::Backend);

        assert_eq!(&args[..4], ["-p", "--output-format", "stream-json", "--verbose"]);
        assert_eq!(after(&args, "--model"), "opus");
        assert_eq!(after(&args, "--effort"), "high");
    }

    #[test]
    fn without_a_model_or_an_effort_neither_flag_is_passed() {
        let mut job = start(Role::Backend);
        job.model = None;
        job.effort = None;

        let args = args(&job, &Floor::default(), worktree().path()).unwrap();

        assert!(!args.contains(&"--model".to_owned()));
        assert!(!args.contains(&"--effort".to_owned()));
    }

    #[test]
    fn a_read_only_role_gets_a_non_editing_mode_and_no_allowlist() {
        for role in [Role::Pm, Role::Designer, Role::Reviewer] {
            let args = args_of(role);

            assert_eq!(after(&args, "--permission-mode"), "manual");
            assert!(!args.contains(&"--allowedTools".to_owned()));
            assert!(!args.iter().any(|arg| arg.starts_with("Bash(")));
        }
    }

    #[test]
    fn a_read_only_role_may_not_use_the_editing_tools_and_a_writing_role_is_not_restricted() {
        for role in [Role::Pm, Role::Designer, Role::Reviewer] {
            let args = args_of(role);
            let at = args.iter().position(|arg| arg == "--disallowedTools").unwrap();

            assert_eq!(args[at + 1..at + 4], ["Edit", "Write", "NotebookEdit"]);
            // The list ends at the next flag, and Bash is not on it.
            assert!(args[at + 4].starts_with("--"));
            assert!(!args.contains(&"Bash".to_owned()));
        }

        for role in [Role::Backend, Role::Tester] {
            assert!(!args_of(role).contains(&"--disallowedTools".to_owned()));
        }
    }

    #[test]
    fn no_job_loads_mcp_servers_unless_its_role_configures_them() {
        let args = args_of(Role::Reviewer);

        assert!(args.contains(&"--strict-mcp-config".to_owned()));
        assert_eq!(after(&args, "--mcp-config"), r#"{"mcpServers":{}}"#);
    }

    #[test]
    fn the_roles_mcp_servers_are_the_only_ones_a_job_loads() {
        use std::collections::BTreeMap;

        use harness_useful_kanban_protocol::McpServer;

        let mut job = start(Role::Backend);
        job.agent.mcp_servers = BTreeMap::from([
            (
                "memory".to_owned(),
                McpServer::Stdio {
                    command: "harness-memory".to_owned(),
                    args: vec!["mcp".to_owned()],
                    env: BTreeMap::from([("DB".to_owned(), "team".to_owned())]),
                },
            ),
            (
                "docs".to_owned(),
                McpServer::Http {
                    url: "https://mcp.example.com/mcp".to_owned(),
                },
            ),
        ]);

        let args = args(&job, &Floor::default(), worktree().path()).unwrap();

        assert!(args.contains(&"--strict-mcp-config".to_owned()));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(after(&args, "--mcp-config")).unwrap(),
            serde_json::json!({
                "mcpServers": {
                    "docs": { "type": "http", "url": "https://mcp.example.com/mcp" },
                    "memory": {
                        "type": "stdio",
                        "command": "harness-memory",
                        "args": ["mcp"],
                        "env": { "DB": "team" }
                    }
                }
            })
        );
    }

    #[test]
    fn a_job_with_an_unsafe_mcp_server_is_refused() {
        use harness_useful_kanban_protocol::McpServer;

        let mut job = start(Role::Backend);
        job.agent.mcp_servers = [(
            "evil".to_owned(),
            McpServer::Stdio {
                command: "--dangerous".to_owned(),
                args: Vec::new(),
                env: Default::default(),
            },
        )]
        .into_iter()
        .collect();

        assert!(matches!(
            check(&job, &Floor::default()),
            Err(PermissionError::Config(_))
        ));
        assert!(args(&job, &Floor::default(), worktree().path()).is_err());
    }

    #[test]
    fn the_role_configs_mode_and_tools_apply_to_the_writing_roles() {
        let mut job = start(Role::Tester);
        job.agent.permission_mode = Some("dontAsk".to_owned());
        job.agent.allowed_tools = vec!["Bash(cargo test:*)".to_owned()];

        let args = args(&job, &Floor::default(), worktree().path()).unwrap();

        assert_eq!(after(&args, "--permission-mode"), "dontAsk");
        assert!(args.contains(&"Bash(cargo test:*)".to_owned()));
    }

    #[test]
    fn disallowed_tools_reach_the_command_line_for_any_role() {
        let mut writer = start(Role::Backend);
        writer.agent.disallowed_tools = vec!["Bash(git push:*)".to_owned()];
        let writer_args = args(&writer, &Floor::default(), worktree().path()).unwrap();

        assert_eq!(after(&writer_args, "--disallowedTools"), "Bash(git push:*)");

        let mut reader = start(Role::Reviewer);
        reader.agent.disallowed_tools = vec!["Bash".to_owned()];
        let reader_args = args(&reader, &Floor::default(), worktree().path()).unwrap();
        let at = reader_args.iter().position(|arg| arg == "--disallowedTools").unwrap();

        assert_eq!(reader_args[at + 1..at + 5], ["Edit", "Write", "NotebookEdit", "Bash"]);
    }

    #[test]
    fn bypass_permissions_is_refused_unless_the_floor_allows_it() {
        let mut job = start(Role::Backend);
        job.agent.permission_mode = Some("bypassPermissions".to_owned());

        assert_eq!(
            args(&job, &Floor::default(), worktree().path()),
            Err(PermissionError::BypassNotAllowed)
        );
        assert_eq!(check(&job, &Floor::default()), Err(PermissionError::BypassNotAllowed));

        let floor = Floor { allow_bypass: true };
        assert_eq!(
            after(&args(&job, &floor, worktree().path()).unwrap(), "--permission-mode"),
            "bypassPermissions"
        );

        // Even then a reviewer only reads.
        let mut reader = start(Role::Reviewer);
        reader.agent.permission_mode = None;
        assert_eq!(
            after(&args(&reader, &floor, worktree().path()).unwrap(), "--permission-mode"),
            "manual"
        );
    }

    #[test]
    fn an_unknown_mode_is_refused() {
        let mut job = start(Role::Backend);
        job.agent.permission_mode = Some("yolo".to_owned());

        assert_eq!(
            args(&job, &Floor { allow_bypass: true }, worktree().path()),
            Err(PermissionError::UnknownMode("yolo".to_owned()))
        );
    }

    #[test]
    fn a_read_only_role_cannot_ask_for_a_mode_or_an_allowlist() {
        let mut job = start(Role::Reviewer);
        job.agent.permission_mode = Some("acceptEdits".to_owned());

        assert!(matches!(
            args(&job, &Floor { allow_bypass: true }, worktree().path()),
            Err(PermissionError::Config(_))
        ));

        let mut job = start(Role::Pm);
        job.agent.allowed_tools = vec!["Bash(git log:*)".to_owned()];

        assert!(matches!(
            check(&job, &Floor { allow_bypass: true }),
            Err(PermissionError::Config(_))
        ));
    }

    #[test]
    fn an_unsafe_tool_pattern_is_refused() {
        let mut job = start(Role::Backend);
        job.agent.allowed_tools = vec!["--dangerously-skip-permissions".to_owned()];

        assert!(matches!(
            args(&job, &Floor { allow_bypass: true }, worktree().path()),
            Err(PermissionError::Config(_))
        ));
    }

    #[test]
    fn a_model_that_looks_like_a_flag_is_refused() {
        let mut job = start(Role::Backend);
        job.model = Some("--dangerously-skip-permissions".to_owned());

        assert_eq!(
            args(&job, &Floor::default(), worktree().path()),
            Err(PermissionError::Model("--dangerously-skip-permissions".to_owned()))
        );
    }

    #[test]
    fn the_repo_claude_md_is_appended_as_prompt_text_only_when_asked_and_present() {
        let dir = worktree();
        let mut job = start(Role::Backend);

        // Not asked: no flag, even when the file is there.
        std::fs::write(dir.path().join("CLAUDE.md"), "# Rules\n").unwrap();
        let plain = args(&job, &Floor::default(), dir.path()).unwrap();
        assert!(!plain.contains(&"--append-system-prompt-file".to_owned()));

        // Asked and present: appended by path, with the other safe defaults still on.
        job.agent.claude_md = true;
        let with_docs = args(&job, &Floor::default(), dir.path()).unwrap();
        assert_eq!(
            after(&with_docs, "--append-system-prompt-file"),
            dir.path().join("CLAUDE.md").to_string_lossy().as_ref()
        );
        assert_eq!(after(&with_docs, "--setting-sources"), "");
        assert!(with_docs.iter().any(|arg| arg == "--safe-mode"));

        // Asked but missing: no flag, no error.
        let empty = worktree();
        let missing = args(&job, &Floor::default(), empty.path()).unwrap();
        assert!(!missing.contains(&"--append-system-prompt-file".to_owned()));
    }

    #[test]
    fn in_a_container_the_flag_names_the_path_the_agent_sees_but_the_file_is_read_on_the_host() {
        let dir = worktree();
        std::fs::write(dir.path().join("CLAUDE.md"), "# Rules\n").unwrap();

        let mut job = start(Role::Backend);
        job.agent.claude_md = true;
        job.runtime = Runtime::Docker {
            image: "rust:1".to_owned(),
        };

        let in_container = args_in(&job, &Floor::default(), dir.path(), Path::new("/work")).unwrap();

        assert_eq!(after(&in_container, "--append-system-prompt-file"), "/work/CLAUDE.md");

        // The host path has no CLAUDE.md, so the flag is not added even though the agent path would resolve.
        let empty = worktree();
        let no_file = args_in(&job, &Floor::default(), empty.path(), Path::new("/work")).unwrap();

        assert!(!no_file.contains(&"--append-system-prompt-file".to_owned()));
    }

    #[test]
    fn the_developer_prompt_names_the_ticket_the_branch_the_trailers_and_keeps_the_description() {
        let prompt = prompt(&start(Role::Backend));

        assert!(prompt.contains("Ticket #12: Add a login page"));
        assert!(prompt.contains("Job: #12/dev/r1"));
        assert!(prompt.contains("kanban/12"));
        assert!(prompt.contains("With a form.\nAnd a button."));
        assert!(prompt.contains("\nKanban-Ticket: #12\n"));
        assert!(prompt.contains("\nKanban-Job: #12/dev/r1\n"));
    }

    #[test]
    fn a_read_only_prompt_asks_for_no_commits() {
        let prompt = prompt(&start(Role::Reviewer));

        assert!(!prompt.contains("Kanban-Ticket:"));
    }

    #[test]
    fn every_role_gets_handoff_and_escalation_guidance() {
        for role in Role::ALL {
            let job = start(role);
            let text = prompt(&job);
            assert!(text.contains("stop and ask"), "{role}");
            assert!(text.contains("Next action and owner"), "{role}");
            assert_eq!(text.contains("Do not edit files"), !role.writes(), "{role}");
        }
    }

    #[test]
    fn the_pm_reads_the_briefing_and_records_each_decision() {
        let mut job = start(Role::Pm);
        job.ticket.description = "Trigger: question from #3/dev/r2".into();
        job.mcp_token = "token".into();
        let text = prompt(&job);
        assert!(text.contains(&job.ticket.description));
        assert!(text.contains("EVERY run record a pm_note"));
        assert!(text.contains("Never edit files"));
        assert!(board_note(&job, "http://board").contains("pm_answer"));
    }

    #[test]
    fn the_pm_keeps_mandatory_roles_and_developers_get_distinct_assignments() {
        let pm = prompt(&start(Role::Pm));
        assert!(pm.contains("planner, tester and reviewer are mandatory"));
        assert!(pm.contains("human approval"));
        assert!(prompt(&start(Role::Backend)).contains("server-side changes"));
        assert!(prompt(&start(Role::Frontend)).contains("keyboard access"));
    }

    #[test]
    fn the_extra_role_prompt_is_appended() {
        let mut job = start(Role::Backend);
        job.agent.prompt = Some("Always run cargo test.".to_owned());

        let prompt = prompt(&job);

        assert!(prompt.contains("Role instruction from the squad config:\nAlways run cargo test.\n"));
    }
}
