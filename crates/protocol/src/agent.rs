//! What a role's agent may do and is asked to do, beyond the safe defaults the adapters ship with.
//!
//! The client sets it per role on the board side (`[squad.<role>.agent]` in the config file for now); it travels to
//! the runner in [`crate::runner::JobStart::agent`], and the runner enforces its own safety floor on top of it: it
//! refuses a job that asks for more than the floor allows.

use std::collections::BTreeMap;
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

/// The most MCP servers a role's agent gets.
pub const MAX_MCP_SERVERS: usize = 10;

/// The longest MCP server name, in characters.
pub const MAX_SERVER_NAME_CHARS: usize = 64;

/// The longest stdio command, in characters.
pub const MAX_COMMAND_CHARS: usize = 200;

/// The longest one argument of a stdio command, in characters.
pub const MAX_ARG_CHARS: usize = 1_000;

/// The most arguments of a stdio command.
pub const MAX_ARGS: usize = 50;

/// The most environment entries of a stdio server.
pub const MAX_ENV: usize = 50;

/// The longest environment variable name, in characters.
pub const MAX_ENV_NAME_CHARS: usize = 128;

/// The longest environment variable value, in characters.
pub const MAX_ENV_VALUE_CHARS: usize = 10_000;

/// The longest URL of a remote MCP server, in characters.
pub const MAX_URL_CHARS: usize = 2_000;

/// One MCP server a role's agent gets. Serializes to the shape the CLIs' `--mcp-config` expects inside
/// `mcpServers`, so the map [`AgentConfig::mcp_servers`] nests under `mcpServers` as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpServer {
    /// Runs a command: `{"type": "stdio", "command": …, "args": […], "env": {…}}`.
    Stdio {
        command: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
    },
    /// A remote server: `{"type": "http", "url": …}`.
    Http { url: String },
}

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
    /// The MCP servers the role's agent gets, by name. The CLIs load exactly these (`--strict-mcp-config`), so the
    /// user's own servers — which may hold the board's token — stay unloaded. Empty means none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mcp_servers: BTreeMap<String, McpServer>,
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

        if self.mcp_servers.len() > MAX_MCP_SERVERS {
            return Err(AgentError::TooManyServers {
                count: self.mcp_servers.len(),
            });
        }

        for (name, server) in &self.mcp_servers {
            if !is_server_name(name) {
                return Err(AgentError::ServerName(name.clone()));
            }

            match server {
                McpServer::Stdio { command, args, env } => {
                    if !is_safe_argument(command, MAX_COMMAND_CHARS) {
                        return Err(AgentError::Command {
                            name: name.clone(),
                            command: command.clone(),
                        });
                    }

                    if args.len() > MAX_ARGS {
                        return Err(AgentError::TooManyArgs {
                            name: name.clone(),
                            count: args.len(),
                        });
                    }

                    for arg in args {
                        if !is_safe_argument(arg, MAX_ARG_CHARS) {
                            return Err(AgentError::Arg {
                                name: name.clone(),
                                arg: arg.clone(),
                            });
                        }
                    }

                    if env.len() > MAX_ENV {
                        return Err(AgentError::TooMuchEnv {
                            name: name.clone(),
                            count: env.len(),
                        });
                    }

                    for (key, value) in env {
                        if !is_env_name(key) {
                            return Err(AgentError::EnvName {
                                name: name.clone(),
                                key: key.clone(),
                            });
                        }

                        if value.chars().count() > MAX_ENV_VALUE_CHARS || value.chars().any(char::is_control) {
                            return Err(AgentError::EnvValue {
                                name: name.clone(),
                                key: key.clone(),
                            });
                        }
                    }
                }
                McpServer::Http { url } => {
                    let ok = (url.starts_with("http://") || url.starts_with("https://"))
                        && url.chars().count() <= MAX_URL_CHARS
                        && !url.chars().any(|c| c.is_whitespace() || c.is_control());

                    if !ok {
                        return Err(AgentError::Url {
                            name: name.clone(),
                            url: url.clone(),
                        });
                    }
                }
            }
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
    /// More than [`MAX_MCP_SERVERS`] MCP servers.
    TooManyServers { count: usize },
    /// A server name that is not letters, digits, `_` and `-`.
    ServerName(String),
    /// A stdio command that is not one safe argument.
    Command { name: String, command: String },
    /// A stdio command with more than [`MAX_ARGS`] arguments.
    TooManyArgs { name: String, count: usize },
    /// A stdio argument that is not one safe argument.
    Arg { name: String, arg: String },
    /// A stdio server with more than [`MAX_ENV`] environment entries.
    TooMuchEnv { name: String, count: usize },
    /// An environment variable name that is not valid.
    EnvName { name: String, key: String },
    /// An environment variable value that is too long or holds a control character.
    EnvValue { name: String, key: String },
    /// An http server whose URL is not `http://`/`https://`, too long, or holds whitespace.
    Url { name: String, url: String },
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
            Self::TooManyServers { count } => {
                write!(
                    f,
                    "{count} MCP servers are configured, but at most {MAX_MCP_SERVERS} are allowed"
                )
            }
            Self::ServerName(name) => write!(
                f,
                "the MCP server name `{name}` must be 1 to {MAX_SERVER_NAME_CHARS} characters of letters, digits, `_` and `-`"
            ),
            Self::Command { name, command } => write!(
                f,
                "the command of the MCP server `{name}` (`{command}`) must be 1 to {MAX_COMMAND_CHARS} characters without control characters, not starting with `-`"
            ),
            Self::TooManyArgs { name, count } => {
                write!(
                    f,
                    "the MCP server `{name}` has {count} arguments, but at most {MAX_ARGS} are allowed"
                )
            }
            Self::Arg { name, arg } => write!(
                f,
                "the argument `{arg}` of the MCP server `{name}` must be 1 to {MAX_ARG_CHARS} characters without control characters, not starting with `-`"
            ),
            Self::TooMuchEnv { name, count } => {
                write!(
                    f,
                    "the MCP server `{name}` has {count} environment entries, but at most {MAX_ENV} are allowed"
                )
            }
            Self::EnvName { name, key } => write!(
                f,
                "the environment name `{key}` of the MCP server `{name}` must be 1 to {MAX_ENV_NAME_CHARS} characters of letters, digits and `_`, not starting with a digit"
            ),
            Self::EnvValue { name, key } => write!(
                f,
                "the environment value of `{key}` of the MCP server `{name}` must be at most {MAX_ENV_VALUE_CHARS} characters without control characters"
            ),
            Self::Url { name, url } => write!(
                f,
                "the URL of the MCP server `{name}` (`{url}`) must start with `http://` or `https://`, be at most {MAX_URL_CHARS} characters and hold no whitespace"
            ),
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

/// True for an MCP server name: letters, digits, `_` and `-`.
fn is_server_name(name: &str) -> bool {
    let length = name.chars().count();

    (1..=MAX_SERVER_NAME_CHARS).contains(&length)
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// True for an environment variable name: letters, digits and `_`, not starting with a digit.
fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    let length = name.chars().count();

    (1..=MAX_ENV_NAME_CHARS).contains(&length)
        && chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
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
            mcp_servers: BTreeMap::from([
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
            ]),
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
                "prompt": "Always run the tests.",
                "mcp_servers": {
                    "memory": {
                        "type": "stdio",
                        "command": "harness-memory",
                        "args": ["mcp"],
                        "env": { "DB": "team" }
                    },
                    "docs": { "type": "http", "url": "https://mcp.example.com/mcp" }
                }
            })
        );

        let back: AgentConfig = serde_json::from_value(json).unwrap();
        assert_eq!(back, config());
    }

    #[test]
    fn mcp_servers_nest_under_mcp_servers_as_the_clis_mcp_config_expects() {
        let config = config();
        let mcp_config = json!({ "mcpServers": config.mcp_servers });

        assert_eq!(
            mcp_config,
            json!({
                "mcpServers": {
                    "memory": {
                        "type": "stdio",
                        "command": "harness-memory",
                        "args": ["mcp"],
                        "env": { "DB": "team" }
                    },
                    "docs": { "type": "http", "url": "https://mcp.example.com/mcp" }
                }
            })
        );

        // Empty args and env are omitted, and an empty map is omitted from the config as a whole.
        let minimal = AgentConfig {
            mcp_servers: BTreeMap::from([(
                "srv".to_owned(),
                McpServer::Stdio {
                    command: "srv".to_owned(),
                    args: Vec::new(),
                    env: BTreeMap::new(),
                },
            )]),
            ..AgentConfig::default()
        };
        assert_eq!(
            serde_json::to_value(&minimal).unwrap(),
            json!({ "mcp_servers": { "srv": { "type": "stdio", "command": "srv" } } })
        );
        assert_eq!(
            serde_json::to_value(AgentConfig::default()).unwrap(),
            json!({}),
            "no servers configured is omitted from the wire"
        );
    }

    #[test]
    fn mcp_servers_are_validated() {
        assert_eq!(config().validate(Role::Backend), Ok(()));

        let servers_only = AgentConfig {
            mcp_servers: config().mcp_servers.clone(),
            ..AgentConfig::default()
        };
        assert_eq!(
            servers_only.validate(Role::Pm),
            Ok(()),
            "read-only roles get servers too"
        );

        let with = |name: &str, server: McpServer| AgentConfig {
            mcp_servers: BTreeMap::from([(name.to_owned(), server)]),
            ..AgentConfig::default()
        };
        let stdio = |command: &str| McpServer::Stdio {
            command: command.to_owned(),
            args: Vec::new(),
            env: BTreeMap::new(),
        };

        for name in ["", "a b", "a/b", &"n".repeat(MAX_SERVER_NAME_CHARS + 1)] {
            assert!(
                matches!(
                    with(name, stdio("srv")).validate(Role::Backend),
                    Err(AgentError::ServerName(_))
                ),
                "{name:?}"
            );
        }

        for command in ["", "--evil", &"c".repeat(MAX_COMMAND_CHARS + 1), "bad\ncmd"] {
            assert!(
                matches!(
                    with("srv", stdio(command)).validate(Role::Backend),
                    Err(AgentError::Command { .. })
                ),
                "{command:?}"
            );
        }

        let too_many_args = AgentConfig {
            mcp_servers: BTreeMap::from([(
                "srv".to_owned(),
                McpServer::Stdio {
                    command: "srv".to_owned(),
                    args: vec!["a".to_owned(); MAX_ARGS + 1],
                    env: BTreeMap::new(),
                },
            )]),
            ..AgentConfig::default()
        };
        assert!(matches!(
            too_many_args.validate(Role::Backend),
            Err(AgentError::TooManyArgs { .. })
        ));

        let bad_arg = with(
            "srv",
            McpServer::Stdio {
                command: "srv".to_owned(),
                args: vec!["--flag".to_owned()],
                env: BTreeMap::new(),
            },
        );
        assert!(matches!(bad_arg.validate(Role::Backend), Err(AgentError::Arg { .. })));

        for key in ["", "A=B", "1A", "a b"] {
            let server = McpServer::Stdio {
                command: "srv".to_owned(),
                args: Vec::new(),
                env: BTreeMap::from([(key.to_owned(), "v".to_owned())]),
            };
            assert!(
                matches!(
                    with("srv", server).validate(Role::Backend),
                    Err(AgentError::EnvName { .. })
                ),
                "{key:?}"
            );
        }

        let long_value = McpServer::Stdio {
            command: "srv".to_owned(),
            args: Vec::new(),
            env: BTreeMap::from([("A".to_owned(), "v".repeat(MAX_ENV_VALUE_CHARS + 1))]),
        };
        assert!(matches!(
            with("srv", long_value).validate(Role::Backend),
            Err(AgentError::EnvValue { .. })
        ));

        for url in [
            "",
            "ftp://x",
            "https://a b",
            &format!("https://{}", "u".repeat(MAX_URL_CHARS)),
        ] {
            let server = McpServer::Http { url: url.to_owned() };
            assert!(
                matches!(with("srv", server).validate(Role::Backend), Err(AgentError::Url { .. })),
                "{url:?}"
            );
        }

        let too_many = AgentConfig {
            mcp_servers: (0..=MAX_MCP_SERVERS).map(|i| (format!("s{i}"), stdio("srv"))).collect(),
            ..AgentConfig::default()
        };
        assert!(matches!(
            too_many.validate(Role::Backend),
            Err(AgentError::TooManyServers { .. })
        ));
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
        for role in [Role::Backend, Role::Frontend, Role::Tester] {
            assert_eq!(config().validate(role), Ok(()));
        }
    }

    #[test]
    fn a_read_only_role_takes_no_mode_and_no_allowlist() {
        for role in [
            Role::Pm,
            Role::Scout,
            Role::Planner,
            Role::Designer,
            Role::Reviewer,
            Role::SecurityReviewer,
        ] {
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
                matches!(config.validate(Role::Backend), Err(AgentError::Mode(_))),
                "{mode:?}"
            );
        }

        for tool in ["", "--dangerously-skip-permissions", &"t".repeat(201), "bad\ntool"] {
            let config = AgentConfig {
                disallowed_tools: vec![tool.to_owned()],
                ..AgentConfig::default()
            };
            assert!(
                matches!(config.validate(Role::Backend), Err(AgentError::Tool { .. })),
                "{tool:?}"
            );
        }

        let too_many = AgentConfig {
            allowed_tools: vec!["Bash(x:*)".to_owned(); MAX_TOOLS + 1],
            ..AgentConfig::default()
        };
        assert!(matches!(
            too_many.validate(Role::Backend),
            Err(AgentError::TooManyTools { .. })
        ));

        let long_prompt = AgentConfig {
            prompt: Some("p".repeat(MAX_PROMPT_CHARS + 1)),
            ..AgentConfig::default()
        };
        assert_eq!(long_prompt.validate(Role::Pm), Err(AgentError::Prompt));
    }
}
