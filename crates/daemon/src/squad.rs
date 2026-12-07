//! The squad: which harness and model each role uses and how many seats it has.
//!
//! In v0 the squad is the `[squad.<role>]` tables of the config file, read when the daemon starts. A role the file does
//! not mention gets one seat and the `claude` harness with no model.

use harness_useful_kanban_protocol::Role;
use serde::{Deserialize, Serialize};

/// The longest model name, in characters.
pub const MAX_MODEL_CHARS: usize = 100;

/// The seats a role has in v0.
pub const SEATS: u32 = 1;

/// A coding CLI a job runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Claude,
    Codex,
    Gemini,
    Vibe,
    Opencode,
}

impl Harness {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Vibe => "vibe",
            Self::Opencode => "opencode",
        }
    }
}

/// What one role runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleConfig {
    pub harness: Harness,
    pub model: Option<String>,
    pub seats: u32,
}

impl Default for RoleConfig {
    fn default() -> Self {
        Self {
            harness: Harness::Claude,
            model: None,
            seats: SEATS,
        }
    }
}

/// Why a `[squad.<role>]` table is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SquadError {
    #[error("`squad.{role}.seats` is {seats}, but v0 runs exactly 1 seat per role")]
    Seats { role: Role, seats: i64 },

    #[error(
        "`squad.{role}.model` must be 1 to {MAX_MODEL_CHARS} characters of letters, digits and `. _ : / @ -`, not starting with `-`"
    )]
    Model { role: Role },
}

/// The config of every role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Squad {
    pub pm: RoleConfig,
    pub designer: RoleConfig,
    pub developer: RoleConfig,
    pub tester: RoleConfig,
    pub reviewer: RoleConfig,
}

impl Squad {
    pub fn role(&self, role: Role) -> &RoleConfig {
        match role {
            Role::Pm => &self.pm,
            Role::Designer => &self.designer,
            Role::Developer => &self.developer,
            Role::Tester => &self.tester,
            Role::Reviewer => &self.reviewer,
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
    designer: Option<RoleFile>,
    developer: Option<RoleFile>,
    tester: Option<RoleFile>,
    reviewer: Option<RoleFile>,
}

/// A `[squad.<role>]` table as the file writes it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleFile {
    seats: Option<i64>,
    harness: Option<Harness>,
    model: Option<String>,
}

impl SquadFile {
    /// Checks every table and fills in what it leaves out.
    pub(crate) fn resolve(self) -> Result<Squad, SquadError> {
        Ok(Squad {
            pm: resolve_role(Role::Pm, self.pm)?,
            designer: resolve_role(Role::Designer, self.designer)?,
            developer: resolve_role(Role::Developer, self.developer)?,
            tester: resolve_role(Role::Tester, self.tester)?,
            reviewer: resolve_role(Role::Reviewer, self.reviewer)?,
        })
    }
}

fn resolve_role(role: Role, file: Option<RoleFile>) -> Result<RoleConfig, SquadError> {
    let Some(file) = file else {
        return Ok(RoleConfig::default());
    };

    let seats = file.seats.unwrap_or(i64::from(SEATS));

    if seats != i64::from(SEATS) {
        return Err(SquadError::Seats { role, seats });
    }

    if let Some(model) = &file.model
        && !is_model_name(model)
    {
        return Err(SquadError::Model { role });
    }

    Ok(RoleConfig {
        harness: file.harness.unwrap_or(Harness::Claude),
        model: file.model,
        seats: SEATS,
    })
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
