//! The squad: what each role runs on (harness, model, effort and runtime), what its agent may do and is asked to do
//! (`agent`), and how many seats it has.
//!
//! In v0 the squad is the `[squad.<role>]` tables of the config file, read when the daemon starts. A role the file does
//! not mention gets one seat, the `claude` harness with no model, no effort, the `process` runtime and the safe
//! agent defaults.

pub use harness_useful_kanban_protocol::Harness;
use std::collections::BTreeMap;

use harness_useful_kanban_protocol::{AgentConfig, AgentError, Effort, McpServer, Role, Runtime, RuntimeKind};
use serde::Deserialize;

/// The longest model name, in characters.
pub const MAX_MODEL_CHARS: usize = 100;

/// The longest container image name, in characters.
pub const MAX_IMAGE_CHARS: usize = 200;

/// The seats a role has when the config says nothing.
pub const DEFAULT_SEATS: u32 = 1;

/// The most seats one role may have.
pub const MAX_SEATS: u32 = 16;

/// What one role runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleConfig {
    pub harness: Harness,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub runtime: Runtime,
    /// What the role's agent may do and is asked to do, beyond the harness's safe defaults; travels in `job.start`.
    pub agent: AgentConfig,
    pub seats: u32,
}

impl Default for RoleConfig {
    fn default() -> Self {
        Self {
            harness: Harness::Claude,
            model: None,
            effort: None,
            runtime: Runtime::Process,
            agent: AgentConfig::default(),
            seats: DEFAULT_SEATS,
        }
    }
}

/// Why a `[squad.<role>]` table is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SquadError {
    #[error("`squad.{role}.seats` is {seats}, but it must be 1 to {MAX_SEATS}")]
    Seats { role: Role, seats: i64 },

    #[error(
        "`squad.{role}.model` must be 1 to {MAX_MODEL_CHARS} characters of letters, digits and `. _ : / @ -`, not starting with `-`"
    )]
    Model { role: Role },

    #[error("`squad.{role}.effort` is `{value}`, but it must be one of low, medium, high, xhigh, max")]
    Effort { role: Role, value: String },

    #[error("`squad.{role}.runtime` is `{value}`, but it must be `process` or `docker`")]
    Runtime { role: Role, value: String },

    #[error("`squad.{role}.image` is required when `squad.{role}.runtime` is `docker`")]
    ImageMissing { role: Role },

    #[error(
        "`squad.{role}.image` is set, but `squad.{role}.runtime` is `process`; an image needs `runtime = \"docker\"`"
    )]
    ImageUnused { role: Role },

    #[error("`squad.{role}.image` must be 1 to {MAX_IMAGE_CHARS} characters without whitespace, not starting with `-`")]
    Image { role: Role },

    #[error("`squad.{role}.agent` is invalid: {source}")]
    Agent { role: Role, source: AgentError },
}

/// The config of every role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Squad {
    pub pm: RoleConfig,
    pub scout: RoleConfig,
    pub planner: RoleConfig,
    pub designer: RoleConfig,
    pub backend: RoleConfig,
    pub frontend: RoleConfig,
    pub tester: RoleConfig,
    pub reviewer: RoleConfig,
    pub security_reviewer: RoleConfig,
}

impl Squad {
    pub fn role(&self, role: Role) -> &RoleConfig {
        match role {
            Role::Pm => &self.pm,
            Role::Scout => &self.scout,
            Role::Planner => &self.planner,
            Role::Designer => &self.designer,
            Role::Backend => &self.backend,
            Role::Frontend => &self.frontend,
            Role::Tester => &self.tester,
            Role::Reviewer => &self.reviewer,
            Role::SecurityReviewer => &self.security_reviewer,
        }
    }
}

/// The seat ids of a role: `<role>-1` and so on.
pub fn seat_ids(role: Role, seats: u32) -> impl Iterator<Item = String> {
    (1..=seats).map(move |number| format!("{role}-{number}"))
}

/// The `[squad]` table as the file writes it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SquadFile {
    pm: Option<RoleFile>,
    scout: Option<RoleFile>,
    planner: Option<RoleFile>,
    designer: Option<RoleFile>,
    backend: Option<RoleFile>,
    frontend: Option<RoleFile>,
    tester: Option<RoleFile>,
    reviewer: Option<RoleFile>,
    security_reviewer: Option<RoleFile>,
}

/// A `[squad.<role>]` table as the file writes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleFile {
    seats: Option<i64>,
    harness: Option<Harness>,
    model: Option<String>,
    effort: Option<String>,
    runtime: Option<String>,
    image: Option<String>,
    agent: Option<AgentFile>,
}

/// A `[squad.<role>.agent]` table as the file writes it: what the role's agent may do and is asked to do, beyond the
/// safe defaults. Everything left out keeps the default.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentFile {
    permission_mode: Option<String>,
    allowed_tools: Option<Vec<String>>,
    disallowed_tools: Option<Vec<String>>,
    claude_md: Option<bool>,
    prompt: Option<String>,
    mcp_servers: Option<BTreeMap<String, McpServer>>,
}

impl AgentFile {
    fn resolve(self, role: Role) -> Result<AgentConfig, SquadError> {
        let agent = AgentConfig {
            permission_mode: self.permission_mode,
            allowed_tools: self.allowed_tools.unwrap_or_default(),
            disallowed_tools: self.disallowed_tools.unwrap_or_default(),
            claude_md: self.claude_md.unwrap_or(false),
            prompt: self.prompt,
            mcp_servers: self.mcp_servers.unwrap_or_default(),
        };

        agent
            .validate(role)
            .map_err(|source| SquadError::Agent { role, source })?;

        Ok(agent)
    }
}

impl SquadFile {
    /// Checks every table and fills in what it leaves out.
    pub(crate) fn resolve(self) -> Result<Squad, SquadError> {
        Ok(Squad {
            pm: resolve_role(Role::Pm, self.pm)?,
            scout: resolve_role(Role::Scout, self.scout)?,
            planner: resolve_role(Role::Planner, self.planner)?,
            designer: resolve_role(Role::Designer, self.designer)?,
            backend: resolve_role(Role::Backend, self.backend)?,
            frontend: resolve_role(Role::Frontend, self.frontend)?,
            tester: resolve_role(Role::Tester, self.tester)?,
            reviewer: resolve_role(Role::Reviewer, self.reviewer)?,
            security_reviewer: resolve_role(Role::SecurityReviewer, self.security_reviewer)?,
        })
    }
}

fn resolve_role(role: Role, file: Option<RoleFile>) -> Result<RoleConfig, SquadError> {
    let Some(file) = file else {
        return Ok(RoleConfig::default());
    };

    let seats = file.seats.unwrap_or(i64::from(DEFAULT_SEATS));

    if !(1..=i64::from(MAX_SEATS)).contains(&seats) {
        return Err(SquadError::Seats { role, seats });
    }

    let seats = u32::try_from(seats).unwrap_or(DEFAULT_SEATS);

    if let Some(model) = &file.model
        && !is_model_name(model)
    {
        return Err(SquadError::Model { role });
    }

    let effort = file
        .effort
        .map(|value| value.parse::<Effort>().map_err(|_| SquadError::Effort { role, value }))
        .transpose()?;

    Ok(RoleConfig {
        harness: file.harness.unwrap_or(Harness::Claude),
        model: file.model,
        effort,
        runtime: resolve_runtime(role, file.runtime, file.image)?,
        agent: file
            .agent
            .map(|agent| agent.resolve(role))
            .transpose()?
            .unwrap_or_default(),
        seats,
    })
}

/// The runtime a role names; `docker` needs an `image` and `process` takes none.
fn resolve_runtime(role: Role, runtime: Option<String>, image: Option<String>) -> Result<Runtime, SquadError> {
    let kind = match runtime {
        None => RuntimeKind::Process,
        Some(value) => value
            .parse::<RuntimeKind>()
            .map_err(|_| SquadError::Runtime { role, value })?,
    };

    match (kind, image) {
        (RuntimeKind::Process, None) => Ok(Runtime::Process),
        (RuntimeKind::Process, Some(_)) => Err(SquadError::ImageUnused { role }),
        (RuntimeKind::Docker, None) => Err(SquadError::ImageMissing { role }),
        (RuntimeKind::Docker, Some(image)) if is_image_name(&image) => Ok(Runtime::Docker { image }),
        (RuntimeKind::Docker, Some(_)) => Err(SquadError::Image { role }),
    }
}

/// True for an image name a runner can pass to a container tool as one argument.
fn is_image_name(image: &str) -> bool {
    (1..=MAX_IMAGE_CHARS).contains(&image.chars().count())
        && !image.starts_with('-')
        && !image.chars().any(char::is_whitespace)
}

/// True for a model name a runner can pass to a CLI as one argument: no blanks, no shell or option syntax.
fn is_model_name(model: &str) -> bool {
    let length = model.chars().count();

    (1..=MAX_MODEL_CHARS).contains(&length)
        && !model.starts_with('-')
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '@' | '-'))
}
