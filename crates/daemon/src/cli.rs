//! The command line, parsed by hand.
//!
//! `serve [--config PATH] [--listen ADDR] [--data-dir DIR]` is the default command, `token [--config PATH]
//! [--data-dir DIR]` prints the token, and `--version` and `--help` print and stop. A usage error exits 2, a failure 1.

use std::fmt;
use std::path::PathBuf;

/// What the user asked for.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Serve(Flags),
    Token(Flags),
    Mcp(Flags),
    UserAdd(Flags, String),
    UserList(Flags),
    Version,
    Help,
}

/// The options that override the config file and the environment.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub config: Option<PathBuf>,
    pub listen: Option<String>,
    pub data_dir: Option<PathBuf>,
}

/// The command line is not one the daemon understands.
#[derive(Debug, PartialEq, Eq)]
pub struct UsageError(String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

pub const USAGE: &str = "\
Usage: harness-useful-kanban [serve] [--config PATH] [--listen ADDR] [--data-dir DIR]
       harness-useful-kanban token [--config PATH] [--data-dir DIR]
       harness-useful-kanban mcp [--config PATH] [--data-dir DIR]
       harness-useful-kanban user add USERNAME [--config PATH] [--data-dir DIR]
       harness-useful-kanban user list [--config PATH] [--data-dir DIR]
       harness-useful-kanban --version | --help

Commands:
  serve       Run the daemon and the board (the default).
  token       Print the token that signs in to the board, making it first when there is none.
  mcp         Serve the board's MCP tools over stdio, for a local agent that spawns this command.
  user add    Add a board user; the password is read from standard input (pipe it, so it stays out of the
              shell history). The username signs in on the board with that password.
  user list   Print the board's users, one per line.

Options:
  --config PATH    TOML config file (default: <data dir>/config.toml).
  --listen ADDR    IP:PORT to listen on, loopback only (default: 127.0.0.1:4327).
  --data-dir DIR   Folder of the database and the token.

Environment: HARNESS_KANBAN_CONFIG, HARNESS_KANBAN_LISTEN, HARNESS_KANBAN_DATA_DIR, HARNESS_KANBAN_TOKEN.
Flags beat the environment, which beats the config file.
";

/// Reads the arguments after the program name.
pub fn parse(args: &[String]) -> Result<Command, UsageError> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Command::Help);
    }

    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        return Ok(Command::Version);
    }

    match args.first().map(String::as_str) {
        Some("serve") => Ok(Command::Serve(parse_flags(&args[1..], true)?)),
        Some("token") => Ok(Command::Token(parse_flags(&args[1..], false)?)),
        Some("mcp") => Ok(Command::Mcp(parse_flags(&args[1..], false)?)),
        Some("user") => match args.get(1).map(String::as_str) {
            Some("add") => {
                let Some(username) = args.get(2) else {
                    return Err(UsageError("`user add` needs a username".to_owned()));
                };
                if args.len() > 3 && args[3].starts_with('-') {
                    return Ok(Command::UserAdd(parse_flags(&args[3..], false)?, username.clone()));
                }
                if args.len() > 3 {
                    return Err(UsageError("too many arguments for `user add`".to_owned()));
                }

                Ok(Command::UserAdd(parse_flags(&[], false)?, username.clone()))
            }
            Some("list") => Ok(Command::UserList(parse_flags(&args[2..], false)?)),
            _ => Err(UsageError("`user` needs `add USERNAME` or `list`".to_owned())),
        },
        Some(arg) if !arg.starts_with('-') => Err(UsageError(format!("unknown command `{arg}`"))),
        _ => Ok(Command::Serve(parse_flags(args, true)?)),
    }
}

/// Reads `--name VALUE` and `--name=VALUE` options. `--listen` is only for `serve`.
fn parse_flags(args: &[String], allow_listen: bool) -> Result<Flags, UsageError> {
    let mut flags = Flags::default();
    let mut rest = args.iter();

    while let Some(arg) = rest.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (arg.as_str(), None),
        };

        let known = matches!(name, "--config" | "--data-dir") || (allow_listen && name == "--listen");
        if !known {
            return Err(UsageError(format!("unknown option `{arg}`")));
        }

        let value = match inline {
            Some(value) => value,
            None => rest
                .next()
                .cloned()
                .ok_or_else(|| UsageError(format!("`{name}` needs a value")))?,
        };

        let repeated = match name {
            "--config" => flags.config.replace(PathBuf::from(value)).is_some(),
            "--data-dir" => flags.data_dir.replace(PathBuf::from(value)).is_some(),
            _ => flags.listen.replace(value).is_some(),
        };
        if repeated {
            return Err(UsageError(format!("`{name}` is given twice")));
        }
    }

    Ok(flags)
}
