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
       harness-useful-kanban --version | --help

Commands:
  serve    Run the daemon and the board (the default).
  token    Print the token that signs in to the board, making it first when there is none.
  mcp      Serve the board's MCP tools over stdio, for a local agent that spawns this command.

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
