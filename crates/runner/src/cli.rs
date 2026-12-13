//! The command line: `--version`, `--help` and `run`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use harness_useful_kanban_protocol::PROTOCOL_VERSION;

use crate::claude::Floor;
use crate::daemon_url::{DEFAULT_URL, DaemonUrl};
use crate::env::Vars;
use crate::token::{TokenSource, default_token_file, var};
use crate::{Settings, VERSION};

/// The environment variable that holds the daemon's address.
pub const ENV_URL: &str = "HARNESS_KANBAN_URL";

/// The runner's folder name inside the per-machine data folder.
const APP_FOLDER: &str = "harness-useful-runner";

/// How often `--recheck` asks again what the runner offers when it is not given, and the limits it accepts (0 is off).
const DEFAULT_RECHECK_SECS: u64 = 30;
const MIN_RECHECK_SECS: u64 = 5;
const MAX_RECHECK_SECS: u64 = 3600;

/// What the command line asks for.
#[derive(Debug)]
pub enum Command {
    Version,
    Help,
    Run(Box<Settings>),
}

/// The command line is wrong; the text says how.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct UsageError(pub String);

/// The text `--help` prints.
pub fn usage() -> String {
    format!(
        "Usage: harness-useful-runner --version | --help\n\
         \x20      harness-useful-runner run [options]\n\n\
         Runs agent CLIs for harness-useful-kanban, which speaks protocol {PROTOCOL_VERSION}.\n\n\
         Options of `run`:\n\
         \x20 --daemon <url>             the daemon, on this machine (default {DEFAULT_URL}, or {ENV_URL})\n\
         \x20 --token-file <path>        the file that holds the daemon's token (the token itself goes in HARNESS_KANBAN_TOKEN)\n\
         \x20 --claude <path>            the claude program (default: claude); inside a docker job its file name is\n\
         \x20                             the command the job's image runs\n\
         \x20 --codex <path>             the codex program (default: codex), also names the CLI inside its image\n\
         \x20 --docker <path>            the docker program, for runtime = \"docker\" jobs (default: docker);\n\
         \x20                             docker is offered only when `docker version` answers\n\
         \x20 --recheck <seconds>        how often a connected runner checks again which CLIs and docker it can offer, so a\n\
         \x20                             docker job queued while docker was down starts once it is up (default {DEFAULT_RECHECK_SECS};\n\
         \x20                             {MIN_RECHECK_SECS} to {MAX_RECHECK_SECS}, or 0 to never check again)\n\
         \x20 --slots <n>                how many jobs this runner takes at once (default 1, at most 16)\n\
         \x20 --label <name>             a label this runner has, repeatable (e.g. --label gpu); a role whose\n\
         \x20                             `requires` names it gets this runner's jobs\n\
         \x20 --work-dir <path>          where jobs make their worktrees (default: <data folder>/{APP_FOLDER}/work);\n\
         \x20                             one runner per folder: the folder is locked while this one runs\n\
         \x20 --allow-bypass             the safety floor: allow a job to ask for the bypassPermissions permission mode\n\
         \n\
         What an agent may do beyond the safe defaults is configured per role on the daemon's board\n\
         ([squad.<role>.agent]); it arrives with every job. This runner only adds its floor on top."
    )
}

/// Reads the command line. `env` is the runner's own environment; it is only read, and a copy goes in the settings
/// that start the agent CLIs.
pub fn parse(args: Vec<OsString>, env: Vars) -> Result<Command, UsageError> {
    let mut args = args.into_iter();

    let Some(first) = args.next() else {
        return Err(UsageError("a command is required".to_owned()));
    };

    match first.to_str() {
        Some("--version") if args.len() == 0 => Ok(Command::Version),
        Some("--help") if args.len() == 0 => Ok(Command::Help),
        Some("run") => parse_run(args.collect(), env).map(|settings| Command::Run(Box::new(settings))),
        _ => Err(UsageError(format!("unknown command `{}`", first.to_string_lossy()))),
    }
}

/// The flags of `run`, as given.
#[derive(Default)]
struct Flags {
    daemon: Option<String>,
    token_file: Option<PathBuf>,
    claude: Option<PathBuf>,
    codex: Option<PathBuf>,
    docker: Option<PathBuf>,
    slots: Option<u32>,
    recheck: Option<u64>,
    labels: Vec<String>,
    id: Option<String>,
    work_dir: Option<PathBuf>,
    allow_bypass: bool,
}

fn parse_run(args: Vec<OsString>, env: Vars) -> Result<Settings, UsageError> {
    let mut flags = Flags::default();
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else {
            return Err(UsageError(format!("unknown option `{}`", arg.to_string_lossy())));
        };

        // `--flag=value` and `--flag value` both work.
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(OsString::from(value))),
            _ => (text, None),
        };

        if name == "--allow-bypass" {
            if inline.is_some() {
                return Err(UsageError("--allow-bypass takes no value".to_owned()));
            }

            flags.allow_bypass = true;

            continue;
        }

        if !matches!(
            name,
            "--daemon"
                | "--token-file"
                | "--claude"
                | "--codex"
                | "--docker"
                | "--slots"
                | "--recheck"
                | "--label"
                | "--id"
                | "--work-dir"
        ) {
            return Err(UsageError(format!("unknown option `{text}`")));
        }

        let value = inline
            .or_else(|| args.next())
            .ok_or_else(|| UsageError(format!("{name} needs a value")))?;

        let name = name.to_owned();
        store(&mut flags, &name, value)?;
    }

    settings(flags, env)
}

fn store(flags: &mut Flags, name: &str, value: OsString) -> Result<(), UsageError> {
    let text = |value: OsString| {
        value
            .into_string()
            .map_err(|_| UsageError(format!("{name} must be text")))
    };

    match name {
        "--daemon" => flags.daemon = Some(text(value)?),
        "--token-file" => flags.token_file = Some(PathBuf::from(value)),
        "--codex" => flags.codex = Some(PathBuf::from(value)),
        "--claude" => flags.claude = Some(PathBuf::from(value)),
        "--docker" => flags.docker = Some(PathBuf::from(value)),
        "--label" => {
            let label = text(value)?;

            if !harness_useful_kanban_protocol::handshake::is_valid_label(&label) {
                return Err(UsageError(format!(
                    "--label `{label}` is not a label: 1 to 64 characters of letters, digits and `- _ .`, not starting with `-`"
                )));
            }

            flags.labels.push(label);
        }
        "--id" => {
            let id = text(value)?;

            if !harness_useful_kanban_protocol::handshake::is_valid_label(&id) {
                return Err(UsageError(format!(
                    "--id `{id}` is not an id: 1 to 64 characters of letters, digits and `- _ .`, not starting with `-`"
                )));
            }

            flags.id = Some(id);
        }
        "--slots" => {
            let text = text(value)?;

            flags.slots = Some(
                text.parse::<u32>()
                    .ok()
                    .filter(|slots| (1..=crate::capabilities::MAX_SLOTS).contains(slots))
                    .ok_or_else(|| {
                        UsageError(format!(
                            "--slots must be 1 to {}, not `{text}`",
                            crate::capabilities::MAX_SLOTS
                        ))
                    })?,
            );
        }
        "--recheck" => {
            let text = text(value)?;

            flags.recheck = Some(
                text.parse::<u64>()
                    .ok()
                    .filter(|seconds| *seconds == 0 || (MIN_RECHECK_SECS..=MAX_RECHECK_SECS).contains(seconds))
                    .ok_or_else(|| {
                        UsageError(format!(
                            "--recheck must be 0 (off) or {MIN_RECHECK_SECS} to {MAX_RECHECK_SECS} seconds, not `{text}`"
                        ))
                    })?,
            );
        }
        _ => flags.work_dir = Some(PathBuf::from(value)),
    }

    Ok(())
}

fn settings(flags: Flags, env: Vars) -> Result<Settings, UsageError> {
    let daemon_text = flags
        .daemon
        .or_else(|| var(&env, ENV_URL).and_then(|url| url.into_string().ok()))
        .unwrap_or_else(|| DEFAULT_URL.to_owned());
    let daemon = DaemonUrl::parse(&daemon_text).map_err(|error| UsageError(error.to_string()))?;

    let token = match (var(&env, crate::token::ENV_TOKEN), flags.token_file) {
        (Some(value), _) => TokenSource::Value(
            value
                .into_string()
                .map_err(|_| UsageError("the token must be text".to_owned()))?,
        ),
        (None, Some(path)) => TokenSource::File(path),
        (None, None) => TokenSource::File(default_token_file(&env).ok_or_else(|| {
            UsageError("cannot find the daemon's data folder; pass --token-file or set HARNESS_KANBAN_TOKEN".to_owned())
        })?),
    };

    // Jobs run in other folders, so a relative folder would mean something else there: it is the runner's own.
    let work_dir = match flags.work_dir {
        Some(dir) => std::path::absolute(&dir)
            .map_err(|error| UsageError(format!("cannot resolve --work-dir {}: {error}", dir.display())))?,
        None => dirs::data_local_dir()
            .map(|dir| dir.join(APP_FOLDER).join("work"))
            .ok_or_else(|| UsageError("cannot find a data folder for the worktrees; pass --work-dir".to_owned()))?,
    };

    let floor = Floor {
        allow_bypass: flags.allow_bypass,
    };

    Ok(Settings {
        daemon,
        token,
        codex: flags.codex.unwrap_or_else(|| PathBuf::from("codex")),
        claude: flags.claude.unwrap_or_else(|| PathBuf::from("claude")),
        docker: flags.docker.unwrap_or_else(|| PathBuf::from("docker")),
        slots: flags.slots.unwrap_or(crate::capabilities::DEFAULT_SLOTS),
        recheck: Duration::from_secs(flags.recheck.unwrap_or(DEFAULT_RECHECK_SECS)),
        labels: flags.labels,
        id: flags.id,
        work_dir,
        floor,
        env,
    })
}

/// The text `--version` prints.
pub fn version_line() -> String {
    format!("harness-useful-runner {VERSION}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn env(pairs: &[(&str, &str)]) -> Vars {
        pairs
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    fn run(arguments: &[&str], environment: &[(&str, &str)]) -> Result<Box<Settings>, UsageError> {
        match parse(args(arguments), env(environment))? {
            Command::Run(settings) => Ok(settings),
            other => panic!("not run: {other:?}"),
        }
    }

    #[test]
    fn version_and_help_stand_alone() {
        assert!(matches!(parse(args(&["--version"]), env(&[])), Ok(Command::Version)));
        assert!(matches!(parse(args(&["--help"]), env(&[])), Ok(Command::Help)));
        assert!(parse(args(&["--version", "x"]), env(&[])).is_err());
        assert!(parse(args(&[]), env(&[])).is_err());
        assert!(parse(args(&["serve"]), env(&[])).is_err());
    }

    #[test]
    fn defaults_come_from_the_environment_then_the_built_in_ones() {
        let settings = run(
            &["run", "--work-dir", "/w"],
            &[
                ("HARNESS_KANBAN_TOKEN", "tok"),
                ("HARNESS_KANBAN_URL", "http://localhost:9"),
            ],
        )
        .unwrap();

        assert_eq!(settings.daemon.runner_url(), "ws://localhost:9/runner");
        assert_eq!(settings.token, TokenSource::Value("tok".to_owned()));
        assert_eq!(settings.claude, PathBuf::from("claude"));
        assert_eq!(settings.docker, PathBuf::from("docker"));
        // On Windows "/w" is not absolute, so the runner resolves it against the current folder.
        assert_eq!(
            settings.work_dir,
            std::path::absolute(std::path::Path::new("/w")).unwrap()
        );

        let settings = run(&["run", "--work-dir", "/w", "--token-file", "/t"], &[]).unwrap();

        assert_eq!(settings.daemon.runner_url(), "ws://127.0.0.1:4327/runner");
        assert_eq!(settings.token, TokenSource::File("/t".into()));
    }

    #[test]
    fn a_relative_work_dir_is_made_absolute_against_the_current_folder() {
        let settings = run(&["run", "--token-file", "/t", "--work-dir", "jobs/work"], &[]).unwrap();

        assert!(settings.work_dir.is_absolute(), "{:?}", settings.work_dir);
        assert_eq!(
            settings.work_dir,
            std::env::current_dir().unwrap().join("jobs").join("work")
        );
    }

    #[test]
    fn the_token_in_the_environment_wins_over_the_token_file() {
        let settings = run(
            &["run", "--work-dir", "/w", "--token-file", "/t"],
            &[("HARNESS_KANBAN_TOKEN", "tok")],
        )
        .unwrap();

        assert_eq!(settings.token, TokenSource::Value("tok".to_owned()));
    }

    #[test]
    fn the_flags_are_read_in_both_forms() {
        let settings = run(
            &[
                "run",
                "--daemon=http://127.0.0.1:1",
                "--token-file",
                "/t",
                "--claude",
                "/bin/fake",
                "--docker=/bin/fake-docker",
                "--work-dir=/w",
                "--allow-bypass",
            ],
            &[],
        )
        .unwrap();

        assert_eq!(settings.daemon.runner_url(), "ws://127.0.0.1:1/runner");
        assert_eq!(settings.claude, PathBuf::from("/bin/fake"));
        assert_eq!(settings.docker, PathBuf::from("/bin/fake-docker"));
        assert_eq!(settings.floor, Floor { allow_bypass: true });
    }

    #[test]
    fn an_address_off_this_machine_is_a_usage_error() {
        let error = run(
            &[
                "run",
                "--daemon",
                "http://example.com:4327",
                "--token-file",
                "/t",
                "--work-dir",
                "/w",
            ],
            &[],
        )
        .unwrap_err();

        assert!(error.0.contains("not on this machine"));
    }

    #[test]
    fn the_floor_defaults_to_refusing_bypass() {
        let settings = run(&["run", "--token-file", "/t", "--work-dir", "/w"], &[]).unwrap();

        assert_eq!(settings.floor, Floor { allow_bypass: false });
    }

    #[test]
    fn slots_default_to_one_and_take_one_to_sixteen() {
        let settings = run(&["run", "--token-file", "/t", "--work-dir", "/w"], &[]).unwrap();

        assert_eq!(settings.slots, 1);

        let settings = run(&["run", "--token-file", "/t", "--work-dir", "/w", "--slots=4"], &[]).unwrap();

        assert_eq!(settings.slots, 4);

        for bad in ["0", "17", "many"] {
            let error = run(&["run", "--token-file", "/t", "--work-dir", "/w", "--slots", bad], &[]).unwrap_err();

            assert!(error.0.contains("--slots must be 1 to 16"), "{bad}: {error}");
        }
    }

    #[test]
    fn recheck_defaults_to_thirty_seconds_and_takes_zero_or_five_to_3600() {
        let base = ["run", "--token-file", "/t", "--work-dir", "/w"];

        assert_eq!(run(&base, &[]).unwrap().recheck, Duration::from_secs(30));

        for (value, expected) in [("0", 0), ("5", 5), ("3600", 3600), ("90", 90)] {
            let settings = run(&[&base[..], &["--recheck", value]].concat(), &[]).unwrap();

            assert_eq!(settings.recheck, Duration::from_secs(expected), "{value}");
        }

        let settings = run(&[&base[..], &["--recheck=0"]].concat(), &[]).unwrap();

        assert!(settings.recheck.is_zero());

        for bad in ["1", "4", "3601", "-1", "often", ""] {
            let error = run(&[&base[..], &["--recheck", bad]].concat(), &[]).unwrap_err();

            assert!(
                error.0.contains("--recheck must be 0 (off) or 5 to 3600"),
                "{bad}: {error}"
            );
        }
    }

    #[test]
    fn the_permission_flags_moved_to_the_role_config_and_are_unknown_here() {
        for arguments in [
            &["run", "--permission-mode", "bypassPermissions"][..],
            &["run", "--allowed-tool", "Bash(cargo test:*)"][..],
        ] {
            let error = run(&[arguments, &["--token-file", "/t", "--work-dir", "/w"]].concat(), &[]).unwrap_err();

            assert!(error.0.contains("unknown option"), "{arguments:?}: {error}");
        }
    }

    #[test]
    fn labels_are_repeatable_and_checked() {
        let settings = run(
            &[
                "run",
                "--token-file",
                "/t",
                "--work-dir",
                "/w",
                "--label",
                "gpu",
                "--label=os.linux",
            ],
            &[],
        )
        .unwrap();

        assert_eq!(settings.labels, ["gpu", "os.linux"]);

        for bad in ["-gpu", "has space", ""] {
            let error = run(&["run", "--token-file", "/t", "--work-dir", "/w", "--label", bad], &[]).unwrap_err();

            assert!(error.0.contains("not a label"), "{bad}: {error}");
        }
    }

    #[test]
    fn bad_flags_are_usage_errors() {
        for arguments in [
            &["run", "--nope"][..],
            &["run", "--daemon"],
            &["run", "--allow-bypass=1"],
            &["run", "stray"],
        ] {
            assert!(
                run(arguments, &[("HARNESS_KANBAN_TOKEN", "t")]).is_err(),
                "{arguments:?}"
            );
        }
    }
}
