//! What a role's agent may do and is asked to do, beyond the safe defaults the adapters ship with.
//!
//! The client sets it per role on the board side (`[squad.<role>.agent]` in the config file for now); it travels to
//! the runner in [`crate::runner::JobStart::agent`], and the runner enforces its own safety floor on top of it: it
//! refuses a job that asks for more than the floor allows.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::role::Role;

/// The longest permission mode, in characters.
pub const MAX_PERMISSION_MODE_CHARS: usize = 50;

/// The longest tool pattern, in characters.
pub const MAX_TOOL_CHARS: usize = 200;

/// The most tool patterns in one list.
pub const MAX_TOOLS: usize = 50;

/// The longest extra role prompt, in characters.
pub const MAX_PROMPT_CHARS: usize = 20_000;

/// What a role's agent may do and is asked to do, beyond the safe defaults. Every field is optional: a client who
/// sets nothing gets the defaults.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AgentConfig {
    /// The permission mode of the roles that write code; the read-only roles always run non-editing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// Extra tools a writing role's agent may use unasked, on top of the adapter's git allowlist.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_tools: Vec<String>,
    /// Tools the agent may not use at all, on top of the adapter's defaults.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disallowed_tools: Vec<String>,
    /// Load the repository's CLAUDE.md into the agent's prompt. It is appended as prompt text
    /// (`--append-system-prompt-file`), never loaded as settings, so it cannot grant permissions or hooks.
    #[serde(default, skip_serializing_if = "is_false")]
    pub claude_md: bool,
    /// An extra instruction for the role, appended to the role prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// True for a `bool` that should not be serialized.
fn is_false(value: &bool) -> bool {
    !*value
}

impl AgentConfig {
    /// True when every field is unset and the safe defaults apply.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Checks the config of `role`. The fields that become CLI arguments must be single safe arguments. The
    /// permission mode and the allowed tools exist only for the roles that write code: a read-only role gets no
    /// allowlist at all, because `git log --output=<path>` (and the same for `diff` and `show`) writes any file the
    /// agent can reach.
    pub fn validate(&self, role: Role) -> Result<(), AgentError> {
        if let Some(mode) = &self.permission_mode {
            if !role.writes() {
                return Err(AgentError::ModeOnReadOnly {
                    role,
                    mode: mode.clone(),
                });
            }

            if !is_safe_argument(mode, MAX_PERMISSION_MODE_CHARS) || mode.chars().any(char::is_whitespace) {
                return Err(AgentError::Mode(mode.clone()));
            }
        }

        for (field, tools) in [
            ("allowed_tools", &self.allowed_tools),
            ("disallowed_tools", &self.disallowed_tools),
        ] {
            if !role.writes() && field == "allowed_tools" && !tools.is_empty() {
                return Err(AgentError::AllowlistOnReadOnly { role });
            }

            if tools.len() > MAX_TOOLS {
                return Err(AgentError::TooManyTools {
                    field: field.to_owned(),
                    count: tools.len(),
                });
            }

            for tool in tools {
                if !is_safe_argument(tool, MAX_TOOL_CHARS) {
                    return Err(AgentError::Tool {
                        field: field.to_owned(),
                        tool: tool.clone(),
                    });
                }
            }
        }

        if self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.chars().count() > MAX_PROMPT_CHARS)
        {
            return Err(AgentError::Prompt);
        }

        Ok(())
    }
}

/// Why an [`AgentConfig`] is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentError {
    /// `permission_mode` is set for a role that only reads.
    ModeOnReadOnly { role: Role, mode: String },
    /// A permission mode that is not one safe argument.
    Mode(String),
    /// `allowed_tools` is set for a role that only reads; read-only roles get no allowlist.
    AllowlistOnReadOnly { role: Role },
    /// A tool list holds more than [`MAX_TOOLS`] patterns.
    TooManyTools { field: String, count: usize },
    /// A tool pattern that is not one safe argument.
    Tool { field: String, tool: String },
    /// The extra prompt is longer than [`MAX_PROMPT_CHARS`] characters.
    Prompt,
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ModeOnReadOnly { role, mode } => {
                write!(
                    f,
                    "the {role} role only reads, so it takes no permission mode (`{mode}`)"
                )
            }
            Self::Mode(mode) => write!(
                f,
                "the permission mode `{mode}` must be 1 to {MAX_PERMISSION_MODE_CHARS} characters without whitespace, not starting with `-`"
            ),
            Self::AllowlistOnReadOnly { role } => {
                write!(f, "the {role} role only reads, so it takes no allowed tools")
            }
            Self::TooManyTools { field, count } => {
                write!(
                    f,
                    "`{field}` holds {count} patterns, but at most {MAX_TOOLS} are allowed"
                )
            }
            Self::Tool { field, tool } => write!(
                f,
                "a `{field}` pattern `{tool}` must be 1 to {MAX_TOOL_CHARS} characters without control characters, not starting with `-`"
            ),
            Self::Prompt => write!(f, "the extra prompt must be at most {MAX_PROMPT_CHARS} characters"),
        }
    }
}

impl std::error::Error for AgentError {}

/// True for a text a CLI can take as one argument: 1 to `max` characters, no control characters, not starting with
/// `-` (so it cannot be read as a flag). Whitespace is allowed: tool patterns like `Bash(git status:*)` have it.
fn is_safe_argument(text: &str, max: usize) -> bool {
    let length = text.chars().count();

    (1..=max).contains(&length) && !text.starts_with('-') && !text.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn config() -> AgentConfig {
        AgentConfig {
            permission_mode: Some("dontAsk".to_owned()),
            allowed_tools: vec!["Bash(cargo test:*)".to_owned()],
            disallowed_tools: vec!["Bash(git push:*)".to_owned()],
            claude_md: true,
            prompt: Some("Always run the tests.".to_owned()),
        }
    }

    #[test]
    fn the_default_is_empty_and_omitted_from_the_wire() {
        let json = serde_json::to_value(AgentConfig::default()).unwrap();

        assert_eq!(json, json!({}));
        assert!(AgentConfig::default().is_default());
        assert!(!config().is_default());
    }

    #[test]
    fn every_field_round_trips() {
        let json = serde_json::to_value(config()).unwrap();

        assert_eq!(
            json,
            json!({
                "permission_mode": "dontAsk",
                "allowed_tools": ["Bash(cargo test:*)"],
                "disallowed_tools": ["Bash(git push:*)"],
                "claude_md": true,
                "prompt": "Always run the tests."
            })
        );

        let back: AgentConfig = serde_json::from_value(json).unwrap();
        assert_eq!(back, config());
    }

    #[test]
    fn an_empty_object_reads_back_as_the_default() {
        let back: AgentConfig = serde_json::from_value(json!({})).unwrap();

        assert_eq!(back, AgentConfig::default());
    }

    #[test]
    fn a_partial_config_reads_back_with_the_rest_default() {
        let back: AgentConfig = serde_json::from_value(json!({ "claude_md": true })).unwrap();

        assert_eq!(
            back,
            AgentConfig {
                claude_md: true,
                ..AgentConfig::default()
            }
        );
    }

    #[test]
    fn a_writing_role_accepts_a_full_config() {
        for role in [Role::Developer, Role::Tester] {
            assert_eq!(config().validate(role), Ok(()));
        }
    }

    #[test]
    fn a_read_only_role_takes_no_mode_and_no_allowlist() {
        for role in [Role::Pm, Role::Designer, Role::Reviewer] {
            let with_mode = AgentConfig {
                permission_mode: Some("acceptEdits".to_owned()),
                ..AgentConfig::default()
            };
            assert_eq!(
                with_mode.validate(role),
                Err(AgentError::ModeOnReadOnly {
                    role,
                    mode: "acceptEdits".to_owned()
                })
            );

            let with_tools = AgentConfig {
                allowed_tools: vec!["Bash(git log:*)".to_owned()],
                ..AgentConfig::default()
            };
            assert_eq!(with_tools.validate(role), Err(AgentError::AllowlistOnReadOnly { role }));

            // Disallowing more tools and a prompt are fine for a read-only role.
            let narrowed = AgentConfig {
                disallowed_tools: vec!["Bash".to_owned()],
                claude_md: true,
                prompt: Some("Look at the tests too.".to_owned()),
                ..AgentConfig::default()
            };
            assert_eq!(narrowed.validate(role), Ok(()));
        }
    }

    #[test]
    fn unsafe_arguments_are_refused() {
        for mode in ["", "-p", "two words", &"m".repeat(51), "bad\nmode"] {
            let config = AgentConfig {
                permission_mode: Some(mode.to_owned()),
                ..AgentConfig::default()
            };
            assert!(
                matches!(config.validate(Role::Developer), Err(AgentError::Mode(_))),
                "{mode:?}"
            );
        }

        for tool in ["", "--dangerously-skip-permissions", &"t".repeat(201), "bad\ntool"] {
            let config = AgentConfig {
                disallowed_tools: vec![tool.to_owned()],
                ..AgentConfig::default()
            };
            assert!(
                matches!(config.validate(Role::Developer), Err(AgentError::Tool { .. })),
                "{tool:?}"
            );
        }

        let too_many = AgentConfig {
            allowed_tools: vec!["Bash(x:*)".to_owned(); MAX_TOOLS + 1],
            ..AgentConfig::default()
        };
        assert!(matches!(
            too_many.validate(Role::Developer),
            Err(AgentError::TooManyTools { .. })
        ));

        let long_prompt = AgentConfig {
            prompt: Some("p".repeat(MAX_PROMPT_CHARS + 1)),
            ..AgentConfig::default()
        };
        assert_eq!(long_prompt.validate(Role::Pm), Err(AgentError::Prompt));
    }
}
