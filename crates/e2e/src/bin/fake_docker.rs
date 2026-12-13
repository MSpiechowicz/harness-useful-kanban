//! A stand-in for `docker` in tests: it answers `version`, lists no containers, removes any, and on `run` it runs
//! the container's command directly on the host — in the folder mounted at `/work` (or at the `--workdir` path), with the `--env` environment —
//! so a job's worktree is the real one and the test can see what the container saw.
//!
//! `run` records its container name and work folder in a small file in the temp folder; `rm` appends to
//! `<work-dir>/.docker-log` (found through that file), so a test can check that the runner removed the job's
//! container after the job ended. Arguments that name a path inside the container (`/work/...`) are rewritten to
//! the mounted folder, the way the container resolves them the other way round.
//!
//! On Unix the command replaces this process (`exec`), so the pid and process group the runner recorded are the
//! agent's own and a cancel kills it as usual.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

/// Where the work folder of a running container is remembered, so `rm` can log into it.
fn state_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("fake-docker-{name}.workdir"))
}

fn append_log(work_dir: &Path, line: &str) {
    use std::io::Write;

    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(work_dir.join(".docker-log"))
    {
        let _ = writeln!(file, "{line}");
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        Some("version") => {
            println!("27.0.0-fake");

            ExitCode::SUCCESS
        }
        // No containers are ever listed, so the start sweep finds nothing.
        Some("ps") => ExitCode::SUCCESS,
        Some("rm") => {
            for name in &args[1..] {
                let name = name.strip_prefix("-f").unwrap_or(name);

                if let Ok(work_dir) = std::fs::read_to_string(state_file(name)) {
                    append_log(Path::new(&work_dir), &format!("rm -f {name}"));
                    let _ = std::fs::remove_file(state_file(name));
                }
            }

            ExitCode::SUCCESS
        }
        Some("run") => run(&args[1..]),
        // The bridge's gateway: loopback here, so the runner's board relay is reachable from the "container".
        Some("network") => {
            println!("127.0.0.1 ");

            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("fake-docker: unsupported command {args:?}");

            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> ExitCode {
    let mut name = String::new();
    let mut workdir: Option<String> = None;
    // Bind mounts as (source, target).
    let mut mounts: Vec<(String, String)> = Vec::new();
    let mut env: Vec<(OsString, OsString)> = Vec::new();
    let mut rest: Vec<String> = Vec::new();

    let original = args;
    let mut args = args.iter();

    while let Some(arg) = args.next() {
        // `--flag=value` and `--flag value` are the same flag.
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if arg.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (arg.as_str(), None),
        };
        let value = |args: &mut std::slice::Iter<'_, String>| inline.clone().or_else(|| args.next().cloned());

        match flag {
            "--rm" | "-i" | "--init" => {}
            "--name" => name = value(&mut args).unwrap_or_default(),
            "--workdir" => workdir = value(&mut args),
            "--user" | "--security-opt" | "--cap-drop" | "--add-host" => {
                let _ = value(&mut args);
            }
            "-v" | "--volume" => {
                let Some(spec) = value(&mut args) else { break };

                // Split at the last ':' so Windows paths keep their drive letter.
                if let Some((source, target)) = spec.rsplit_once(':') {
                    mounts.push((source.to_owned(), target.to_owned()));
                }
            }
            "--mount" => {
                let Some(spec) = value(&mut args) else { break };
                let field = |key: &str| {
                    spec.split(',')
                        .find_map(|part| part.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))
                        .map(str::to_owned)
                };

                if let (Some(source), Some(target)) = (field("source"), field("target")) {
                    mounts.push((source, target));
                }
            }
            "-e" | "--env" => {
                let Some(pair) = value(&mut args) else { break };

                if let Some((key, value)) = pair.split_once('=') {
                    env.push((OsString::from(key), OsString::from(value)));
                } else if let Some(value) = std::env::var_os(&pair) {
                    // `-e NAME` passes the variable through; the runner's allowlist already decided it may.
                    env.push((OsString::from(&pair), value));
                }
            }
            _ if arg.starts_with('-') => eprintln!("fake-docker: ignoring unknown flag {arg}"),
            _ => {
                rest.push(arg.clone());
                rest.extend(args.cloned());

                break;
            }
        }
    }

    // The worktree is mounted at `/work`, or at its own path with the work dir pointing there.
    let work_mount = mounts
        .iter()
        .find(|(_, target)| target == "/work" || workdir.as_deref() == Some(target.as_str()))
        .map(|(source, _)| PathBuf::from(source));

    let Some(work) = work_mount else {
        eprintln!("fake-docker: run without a work-folder mount: {original:?}");

        return ExitCode::FAILURE;
    };
    let Some(work_dir) = work.parent().map(Path::to_owned) else {
        return ExitCode::FAILURE;
    };

    let Some((_image, command)) = rest.split_first() else {
        eprintln!("fake-docker: run without an image: {original:?}");

        return ExitCode::FAILURE;
    };
    let Some(program) = command.first() else {
        eprintln!("fake-docker: run without a command");

        return ExitCode::FAILURE;
    };

    // Remember where this container's work folder is, so `rm` can log there.
    let _ = std::fs::write(state_file(&name), work_dir.to_string_lossy().as_ref());
    append_log(
        &work_dir,
        &format!("run {name} cmd={} {}", program, command[1..].join(" ")),
    );

    // Paths inside the container name the mounted folder on the host.
    let rewrite = |arg: &str| {
        arg.strip_prefix("/work")
            .map(|rest| work.join(rest.trim_start_matches('/')).to_string_lossy().into_owned())
            .unwrap_or_else(|| arg.to_owned())
    };

    let mut child = Command::new(resolve(program));

    child
        .args(command[1..].iter().map(|arg| rewrite(arg)))
        .current_dir(&work)
        .envs(env)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        // Replace this process: the pid and group the runner recorded become the agent's own.
        let error = child.exec();

        eprintln!("fake-docker: cannot exec {}: {error}", resolve(program).display());

        ExitCode::FAILURE
    }

    #[cfg(not(unix))]
    match child.spawn() {
        Ok(mut child) => match child.wait() {
            Ok(status) => ExitCode::from(status.code().unwrap_or(1) as u8),
            Err(error) => {
                eprintln!("fake-docker: cannot wait: {error}");

                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("fake-docker: cannot start: {error}");

            ExitCode::FAILURE
        }
    }
}

/// The container's command, as a path: next to this binary when it is a bare name (the image's PATH holds it
/// there), else as given.
fn resolve(program: &str) -> PathBuf {
    if program.contains('/') || program.contains(std::path::MAIN_SEPARATOR) {
        return PathBuf::from(program);
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join(program).is_file()
    {
        return dir.join(program);
    }

    PathBuf::from(program)
}
