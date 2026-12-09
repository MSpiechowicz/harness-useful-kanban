//! The squad: what each role runs on (harness, model, effort and runtime), what its agent may do and is asked to do
//! (`agent`), and how many seats it has.
//!
//! In v0 the squad is the `[squad.<role>]` tables of the config file, read when the daemon starts. A role the file does
//! not mention gets one seat, the `claude` harness with no model, no effort, the `process` runtime and the safe
//! agent defaults.

pub use harness_useful_kanban_protocol::Harness;
use std::collections::BTreeMap;

use crate::db::Connection;
use crate::params;
use harness_useful_kanban_protocol::handshake::is_valid_label;
use harness_useful_kanban_protocol::runner::Limits;
use harness_useful_kanban_protocol::{AgentConfig, AgentError, Effort, McpServer, Role, Runtime, RuntimeKind};
use serde::Deserialize;

use crate::project::is_ref_name;

/// The longest model name, in characters.
pub const MAX_MODEL_CHARS: usize = 100;

/// The longest container image name, in characters.
pub const MAX_IMAGE_CHARS: usize = 200;

/// The seats a role has when the config says nothing.
pub const DEFAULT_SEATS: u32 = 1;

/// The most seats one role may have.
pub const MAX_SEATS: u32 = 16;

/// The longest a job may run, in seconds (a day).
pub const MAX_TIMEOUT_SECS: u64 = 86_400;

/// The most a job may cost, in USD.
pub const MAX_COST_USD: f64 = 1_000_000.0;

/// The most secret references one role's jobs get (`[squad.<role>.env]` entries).
pub const MAX_ENV_REFS: usize = 32;

/// The longest an environment variable name may be, in characters.
pub const MAX_ENV_NAME_CHARS: usize = 128;

/// What one role runs on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RoleConfig {
    pub harness: Harness,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub runtime: Runtime,
    /// What the role's agent may do and is asked to do, beyond the harness's safe defaults; travels in `job.start`.
    pub agent: AgentConfig,
    pub seats: u32,
    /// Runner labels this role's jobs need (`requires: [gpu]`); the daemon hands them only to runners that
    /// advertise every one of them.
    pub requires: Vec<String>,
    /// What bounds the role's jobs: wall-clock timeout, optionally a cost budget in USD.
    pub limits: Limits,
    /// The secret references the role's jobs get, as environment variable name to reference (`DATABASE_URL =
    /// "op://Dev/app-db/url"`); the daemon stores references only and the runner resolves them (design 9).
    pub env: BTreeMap<String, String>,
}

impl RoleConfig {
    /// The checks the config file gets, for a role set through the API: the seats in range, the model a name a
    /// CLI can take as one argument, the agent config well formed for the role. The runtime is already typed, so
    /// `process` cannot carry an image and `docker` always has one.
    pub fn validate(&self, role: Role) -> Result<(), SquadError> {
        if !(1..=MAX_SEATS).contains(&self.seats) {
            return Err(SquadError::Seats {
                role,
                seats: i64::from(self.seats),
            });
        }

        if let Some(model) = &self.model
            && !is_model_name(model)
        {
            return Err(SquadError::Model { role });
        }

        for label in &self.requires {
            if !is_valid_label(label) {
                return Err(SquadError::Requires {
                    role,
                    label: label.clone(),
                });
            }
        }

        if !(1..=MAX_TIMEOUT_SECS).contains(&self.limits.timeout_secs) {
            return Err(SquadError::Limits {
                role,
                reason: format!("timeout_secs must be 1 to {MAX_TIMEOUT_SECS}"),
            });
        }

        if let Some(cost) = self.limits.max_cost_usd
            && !(cost.is_finite() && cost > 0.0 && cost <= MAX_COST_USD)
        {
            return Err(SquadError::Limits {
                role,
                reason: format!("max_cost_usd must be more than 0 and at most {MAX_COST_USD}"),
            });
        }

        if self.env.len() > MAX_ENV_REFS {
            return Err(SquadError::Env {
                role,
                reason: format!("at most {MAX_ENV_REFS} entries"),
            });
        }

        for (name, reference) in &self.env {
            if !is_env_name(name) {
                return Err(SquadError::Env {
                    role,
                    reason: format!("`{name}` is not an environment variable name"),
                });
            }

            if !is_ref_name(reference) {
                return Err(SquadError::Env {
                    role,
                    reason: format!("`{reference}` is not a reference a runner can take as one argument"),
                });
            }
        }

        self.agent
            .validate(role)
            .map_err(|source| SquadError::Agent { role, source })?;

        Ok(())
    }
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
            requires: Vec::new(),
            limits: Limits::default(),
            env: BTreeMap::new(),
        }
    }
}

/// True for an environment variable name: 1 to [`MAX_ENV_NAME_CHARS`] characters of letters, digits and `_`, not
/// starting with a digit.
fn is_env_name(text: &str) -> bool {
    let mut chars = text.chars();

    (1..=MAX_ENV_NAME_CHARS).contains(&chars.clone().count())
        && chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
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

    #[error(
        "`squad.{role}.requires` holds `{label}`, but a label is 1 to 64 characters of letters, digits and `- _ .`, not starting with `-`"
    )]
    Requires { role: Role, label: String },

    #[error("`squad.{role}.limits` is invalid: {reason}")]
    Limits { role: Role, reason: String },

    #[error("`squad.{role}.env` is invalid: {reason}")]
    Env { role: Role, reason: String },

    #[error("`squad.{role}.agent` is invalid: {source}")]
    Agent { role: Role, source: AgentError },
}

/// The config of every role.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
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

    /// Every role with its config, in flow order.
    pub fn roles(&self) -> [(Role, &RoleConfig); 9] {
        [
            (Role::Pm, &self.pm),
            (Role::Scout, &self.scout),
            (Role::Planner, &self.planner),
            (Role::Designer, &self.designer),
            (Role::Backend, &self.backend),
            (Role::Frontend, &self.frontend),
            (Role::Tester, &self.tester),
            (Role::Reviewer, &self.reviewer),
            (Role::SecurityReviewer, &self.security_reviewer),
        ]
    }

    /// The checks the config file gets, for a squad set through the API.
    pub fn validate(&self) -> Result<(), SquadError> {
        for (role, config) in self.roles() {
            config.validate(role)?;
        }

        Ok(())
    }

    /// Reads the squad from the database.
    pub fn load(conn: &Connection) -> Result<Self, crate::db::Error> {
        let mut rows = conn.prepare(
            "SELECT role, harness, model, effort, runtime, image, agent, seats, requires, limits, env FROM squad ORDER BY role",
        )?;
        let mut by_role: Vec<(Role, RoleConfig)> = rows
            .query_map((), |row| {
                let role: String = row.get(0)?;
                let config = RoleConfig {
                    harness: row.get::<String>(1)?.parse().map_err(|error| {
                        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                            1,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        ))
                    })?,
                    model: row.get(2)?,
                    effort: row
                        .get::<Option<String>>(3)?
                        .map(|value| value.parse())
                        .transpose()
                        .map_err(|error| {
                            crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                                3,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            ))
                        })?,
                    runtime: match row.get::<String>(4)?.as_str() {
                        "docker" => Runtime::Docker {
                            image: row.get::<String>(5)?,
                        },
                        _ => Runtime::Process,
                    },
                    agent: serde_json::from_str(&row.get::<String>(6)?).map_err(|error| {
                        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                            6,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        ))
                    })?,
                    seats: row.get(7)?,
                    requires: serde_json::from_str(&row.get::<String>(8)?).map_err(|error| {
                        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                            8,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        ))
                    })?,
                    limits: serde_json::from_str(&row.get::<String>(9)?).map_err(|error| {
                        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                            9,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        ))
                    })?,
                    env: serde_json::from_str(&row.get::<String>(10)?).map_err(|error| {
                        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                            10,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        ))
                    })?,
                };

                Ok((
                    role.parse().map_err(|error| {
                        crate::db::Error::Local(rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        ))
                    })?,
                    config,
                ))
            })?
            .collect::<Result<_, _>>()?;

        by_role.sort_by_key(|(role, _)| Role::ALL.iter().position(|r| r == role).unwrap_or(0));

        let mut squad = Squad::default();

        for (role, config) in by_role {
            *squad.role_mut(role) = config;
        }

        Ok(squad)
    }

    pub(crate) fn role_mut(&mut self, role: Role) -> &mut RoleConfig {
        match role {
            Role::Pm => &mut self.pm,
            Role::Scout => &mut self.scout,
            Role::Planner => &mut self.planner,
            Role::Designer => &mut self.designer,
            Role::Backend => &mut self.backend,
            Role::Frontend => &mut self.frontend,
            Role::Tester => &mut self.tester,
            Role::Reviewer => &mut self.reviewer,
            Role::SecurityReviewer => &mut self.security_reviewer,
        }
    }

    /// Replaces every role's row, inside the caller's transaction.
    pub(super) fn replace(conn: &Connection, squad: &Squad) -> Result<(), crate::db::Error> {
        conn.execute("DELETE FROM squad", ())?;

        for (role, config) in squad.roles() {
            let (runtime, image) = match &config.runtime {
                Runtime::Process => ("process", None),
                Runtime::Docker { image } => ("docker", Some(image.as_str())),
            };

            conn.execute(
                "INSERT INTO squad (role, harness, model, effort, runtime, image, agent, seats, requires, limits, env)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    role.as_str(),
                    config.harness.as_str(),
                    config.model,
                    config.effort.map(|effort| effort.as_str()),
                    runtime,
                    image,
                    serde_json::to_string(&config.agent).expect("an agent config serializes"),
                    config.seats,
                    serde_json::to_string(&config.requires).expect("a label list serializes"),
                    serde_json::to_string(&config.limits).expect("limits serialize"),
                    serde_json::to_string(&config.env).expect("an env map serializes"),
                ],
            )?;
        }

        Ok(())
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
    requires: Option<Vec<String>>,
    limits: Option<LimitsFile>,
    agent: Option<AgentFile>,
    env: Option<BTreeMap<String, String>>,
}

/// A `[squad.<role>.limits]` table as the file writes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitsFile {
    timeout_secs: Option<u64>,
    max_cost_usd: Option<f64>,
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

    let requires = file.requires.unwrap_or_default();

    for label in &requires {
        if !is_valid_label(label) {
            return Err(SquadError::Requires {
                role,
                label: label.clone(),
            });
        }
    }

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
        requires,
        limits: resolve_limits(role, file.limits)?,
        env: resolve_env(role, file.env.unwrap_or_default())?,
    })
}

/// The secret references a role names (`[squad.<role>.env]`), checked: names of environment variables mapped to
/// references, at most [`MAX_ENV_REFS`] of them.
fn resolve_env(role: Role, env: BTreeMap<String, String>) -> Result<BTreeMap<String, String>, SquadError> {
    RoleConfig {
        env: env.clone(),
        ..RoleConfig::default()
    }
    .validate(role)?;

    Ok(env)
}

/// The limits a role names; `timeout_secs` defaults to half an hour, a cost budget is optional.
fn resolve_limits(role: Role, file: Option<LimitsFile>) -> Result<Limits, SquadError> {
    let Some(file) = file else {
        return Ok(Limits::default());
    };

    let limits = Limits {
        timeout_secs: file.timeout_secs.unwrap_or(Limits::DEFAULT_TIMEOUT_SECS),
        max_cost_usd: file.max_cost_usd,
    };

    RoleConfig {
        limits,
        ..RoleConfig::default()
    }
    .validate(role)?;

    Ok(limits)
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
