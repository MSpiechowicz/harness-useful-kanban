//! The real binary: the `token` command, and `serve` refusing an address that is not loopback.

use std::process::{Command, Output};

use tempfile::TempDir;

fn run(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_harness-useful-kanban"));
    command.args(args);

    for name in [
        "HARNESS_KANBAN_CONFIG",
        "HARNESS_KANBAN_LISTEN",
        "HARNESS_KANBAN_DATA_DIR",
        "HARNESS_KANBAN_TOKEN",
        "HARNESS_KANBAN_DATABASE_URL",
        "HARNESS_KANBAN_DATABASE_TOKEN",
    ] {
        command.env_remove(name);
    }

    command.envs(env.iter().copied()).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap().trim().to_owned()
}

#[test]
fn the_token_is_made_once_and_reused() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    let args = ["token", "--data-dir", data.to_str().unwrap()];

    let first = run(&args, &[]);
    assert!(first.status.success());

    let token = stdout(&first);
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));

    let second = run(&args, &[]);
    assert_eq!(stdout(&second), token);

    let stored = std::fs::read_to_string(data.join("token")).unwrap();
    assert_eq!(stored.trim(), token);
}

#[cfg(unix)]
#[test]
fn the_token_file_and_data_folder_are_private() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    run(&["token", "--data-dir", data.to_str().unwrap()], &[]);

    let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;

    assert_eq!(mode(&data.join("token")), 0o600);
    assert_eq!(mode(&data), 0o700);
}

#[test]
fn a_damaged_token_file_is_reported_not_replaced() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("token"), "not a token").unwrap();

    let output = run(&["token", "--data-dir", dir.path().to_str().unwrap()], &[]);

    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("token")).unwrap(),
        "not a token"
    );
}

#[test]
fn the_environment_can_set_the_token() {
    let dir = TempDir::new().unwrap();
    let chosen = "an-operator-chosen-token-of-32-chars-or-more";

    let output = run(
        &["token", "--data-dir", dir.path().to_str().unwrap()],
        &[("HARNESS_KANBAN_TOKEN", chosen)],
    );

    assert_eq!(stdout(&output), chosen);
    assert!(!dir.path().join("token").exists());

    let too_short = run(
        &["token", "--data-dir", dir.path().to_str().unwrap()],
        &[("HARNESS_KANBAN_TOKEN", "short")],
    );
    assert_eq!(too_short.status.code(), Some(1));
}

#[test]
fn serve_refuses_a_non_loopback_address_with_exit_1() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");

    let output = run(
        &[
            "serve",
            "--listen",
            "0.0.0.0:4328",
            "--data-dir",
            data.to_str().unwrap(),
        ],
        &[],
    );

    assert_eq!(output.status.code(), Some(1));
    assert!(!output.stderr.is_empty());

    // It refused before creating anything.
    assert!(!data.exists());
}

#[test]
fn serve_refuses_a_squad_with_too_many_seats_and_names_the_field() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("config.toml"), "[squad.backend]\nseats = 17\n").unwrap();

    let output = run(
        &["serve", "--listen", "127.0.0.1:0", "--data-dir", data.to_str().unwrap()],
        &[],
    );
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("squad.backend.seats"), "{stderr}");
    assert!(
        !data.join("kanban.sqlite3").exists(),
        "it refused before opening the database"
    );
}

#[test]
fn a_non_loopback_address_from_the_environment_is_refused_too() {
    let dir = TempDir::new().unwrap();

    let output = run(
        &["--data-dir", dir.path().to_str().unwrap()],
        &[("HARNESS_KANBAN_LISTEN", "192.168.1.20:4327")],
    );

    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn a_usage_error_exits_2_and_help_and_version_exit_0() {
    assert_eq!(run(&["frobnicate"], &[]).status.code(), Some(2));
    assert_eq!(run(&["serve", "--nope"], &[]).status.code(), Some(2));
    assert_eq!(run(&["serve", "--listen"], &[]).status.code(), Some(2));
    assert_eq!(run(&["token", "--listen", "127.0.0.1:1"], &[]).status.code(), Some(2));

    let help = run(&["--help"], &[]);
    assert_eq!(help.status.code(), Some(0));
    assert!(!help.stdout.is_empty());

    let version = run(&["--version"], &[]);
    assert_eq!(version.status.code(), Some(0));
    assert_eq!(
        stdout(&version),
        format!("harness-useful-kanban {}", harness_useful_kanban::VERSION)
    );
}

#[cfg(unix)]
mod unsafe_storage {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;

    use super::{TempDir, run};

    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();

        names
    }

    #[test]
    fn a_data_folder_others_can_write_to_is_refused_and_left_alone() {
        let dir = TempDir::new().unwrap();
        chmod(dir.path(), 0o777);

        let output = run(&["token", "--data-dir", dir.path().to_str().unwrap()], &[]);
        let stderr = String::from_utf8(output.stderr).unwrap();

        assert_eq!(output.status.code(), Some(1));
        assert!(stderr.contains("chmod 700"), "{stderr}");
        assert!(stderr.contains(dir.path().to_str().unwrap()), "{stderr}");
        assert!(names(dir.path()).is_empty());
        assert_eq!(
            std::fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
            0o777
        );

        chmod(dir.path(), 0o700);
    }

    #[test]
    fn a_token_file_open_to_the_group_or_others_is_refused_and_not_printed() {
        let dir = TempDir::new().unwrap();
        let secret = "ab".repeat(32);
        let path = dir.path().join("token");
        std::fs::write(&path, format!("{secret}\n")).unwrap();
        chmod(&path, 0o644);

        let output = run(&["token", "--data-dir", dir.path().to_str().unwrap()], &[]);
        let everything = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );

        assert_eq!(output.status.code(), Some(1));
        assert!(everything.contains("chmod 600"), "{everything}");
        assert!(!everything.contains(&secret));
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o644);
        assert_eq!(names(dir.path()), ["token"]);
    }

    #[test]
    fn a_token_symlink_is_refused() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("elsewhere");
        std::fs::write(&target, format!("{}\n", "cd".repeat(32))).unwrap();
        chmod(&target, 0o600);
        symlink(&target, dir.path().join("token")).unwrap();

        let output = run(&["token", "--data-dir", dir.path().to_str().unwrap()], &[]);
        let stderr = String::from_utf8(output.stderr).unwrap();

        assert_eq!(output.status.code(), Some(1));
        assert!(stderr.contains("symbolic link"), "{stderr}");
        assert!(output.stdout.is_empty());
        assert_eq!(names(dir.path()), ["elsewhere", "token"]);
    }
}

#[test]
fn serve_fails_the_jobs_that_were_running_when_the_daemon_last_stopped() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let path = data.join("kanban.sqlite3");

    let seeded = harness_useful_kanban::db::open(&path).unwrap();
    seeded
        .execute(
            "INSERT INTO tickets (title, station, created_at, updated_at) VALUES ('T', 'dev', 1, 1)",
            (),
        )
        .unwrap();
    seeded
        .execute(
            "INSERT INTO jobs (ticket_id, station, role, round, attempt, seat, harness, state, created_at, started_at, updated_at)
             VALUES (1, 'dev', 'backend', 0, 1, 'backend-1', 'claude', 'running', 1, 1, 1)",
            (),
        )
        .unwrap();
    drop(seeded);

    let mut child = Command::new(env!("CARGO_BIN_EXE_harness-useful-kanban"))
        .args(["serve", "--listen", "127.0.0.1:0", "--data-dir", data.to_str().unwrap()])
        .env("HARNESS_KANBAN_TOKEN", "a-test-token-of-at-least-32-characters-long")
        .env_remove("HARNESS_KANBAN_CONFIG")
        .env_remove("HARNESS_KANBAN_LISTEN")
        .env_remove("HARNESS_KANBAN_DATA_DIR")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let observed = loop {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let (state, result): (String, Option<String>) = conn
            .query_row("SELECT state, result FROM jobs WHERE id = 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        let actor: Option<String> = conn
            .query_row("SELECT actor FROM activity WHERE kind = 'job.failed'", [], |row| {
                row.get(0)
            })
            .ok();

        if state != "running" || std::time::Instant::now() > deadline {
            break (state, result, actor);
        }

        std::thread::sleep(std::time::Duration::from_millis(50));
    };

    child.kill().unwrap();
    child.wait().unwrap();

    assert_eq!(observed.0, "failed");
    assert_eq!(observed.1.as_deref(), Some("the daemon restarted"));
    assert_eq!(observed.2.as_deref(), Some("daemon"));
}

#[test]
fn the_mcp_command_serves_the_tools_over_stdio() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{ChildStdin, Stdio};
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use serde_json::{Value, json};

    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");

    let mut child = Command::new(env!("CARGO_BIN_EXE_harness-useful-kanban"))
        .args(["mcp", "--data-dir", data.to_str().unwrap()])
        .env_remove("HARNESS_KANBAN_CONFIG")
        .env_remove("HARNESS_KANBAN_LISTEN")
        .env_remove("HARNESS_KANBAN_DATA_DIR")
        .env_remove("HARNESS_KANBAN_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = channel::<String>();

    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) if !line.is_empty() => {
                    if tx.send(line).is_err() {
                        return;
                    }
                }
                _ => return,
            }
        }
    });

    let send = |stdin: &mut ChildStdin, message: Value| {
        stdin
            .write_all(message.to_string().as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .unwrap();
    };
    let recv = |rx: &Receiver<String>| {
        serde_json::from_str::<Value>(&rx.recv_timeout(Duration::from_secs(20)).unwrap()).unwrap()
    };

    // The handshake: newline-delimited JSON-RPC, no HTTP, no token.
    send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "0.0.0" }
            }
        }),
    );
    let init = recv(&rx);
    assert_eq!(init["result"]["serverInfo"]["name"], "harness-useful-kanban", "{init}");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18", "{init}");

    send(
        &mut stdin,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    );

    send(&mut stdin, json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let list = recv(&rx);
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"ticket_create"), "{names:?}");
    assert!(names.contains(&"board_list"), "{names:?}");

    // A real call: create a ticket through stdio and read it back from the database the daemon shares.
    send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "ticket_create", "arguments": { "title": "Over stdio" } }
        }),
    );
    let call = recv(&rx);
    assert_eq!(call["result"]["isError"], false, "{call}");
    assert!(
        call["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Over stdio"),
        "{call}"
    );

    let conn = rusqlite::Connection::open(data.join("kanban.sqlite3")).unwrap();
    let title: String = conn
        .query_row("SELECT title FROM tickets WHERE id = 1", [], |row| row.get(0))
        .unwrap();
    assert_eq!(title, "Over stdio");

    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn the_user_add_and_list_commands_manage_board_users() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");

    // `user add alice` reads the password from stdin.
    let mut child = Command::new(env!("CARGO_BIN_EXE_harness-useful-kanban"))
        .args(["user", "add", "alice", "--data-dir", data.to_str().unwrap()])
        .env_remove("HARNESS_KANBAN_CONFIG")
        .env_remove("HARNESS_KANBAN_LISTEN")
        .env_remove("HARNESS_KANBAN_DATA_DIR")
        .env_remove("HARNESS_KANBAN_TOKEN")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    child.stdin.take().unwrap().write_all(b"s3cret\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(stdout(&output), "added #1 `alice`");

    // The password is stored as an Argon2id hash, never in the clear.
    let conn = rusqlite::Connection::open(data.join("kanban.sqlite3")).unwrap();
    let hash: String = conn
        .query_row("SELECT password_hash FROM users WHERE username = 'alice'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(hash.starts_with("$argon2id$"), "{hash}");
    assert!(!hash.contains("s3cret"));

    // Adding the same username again fails and changes nothing.
    let mut child = Command::new(env!("CARGO_BIN_EXE_harness-useful-kanban"))
        .args(["user", "add", "alice", "--data-dir", data.to_str().unwrap()])
        .env_remove("HARNESS_KANBAN_CONFIG")
        .env_remove("HARNESS_KANBAN_LISTEN")
        .env_remove("HARNESS_KANBAN_DATA_DIR")
        .env_remove("HARNESS_KANBAN_TOKEN")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"other\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("taken"));

    // `user list` prints the users.
    let output = run(&["user", "list", "--data-dir", data.to_str().unwrap()], &[]);
    assert!(output.status.success());
    assert_eq!(stdout(&output), "#1\talice");

    // An empty password is refused.
    let mut child = Command::new(env!("CARGO_BIN_EXE_harness-useful-kanban"))
        .args(["user", "add", "bob", "--data-dir", data.to_str().unwrap()])
        .env_remove("HARNESS_KANBAN_CONFIG")
        .env_remove("HARNESS_KANBAN_LISTEN")
        .env_remove("HARNESS_KANBAN_DATA_DIR")
        .env_remove("HARNESS_KANBAN_TOKEN")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("empty"));
}

#[test]
fn serve_refuses_an_invalid_team_database_url_and_names_the_problem() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");

    let output = run(
        &["serve", "--listen", "127.0.0.1:0", "--data-dir", data.to_str().unwrap()],
        &[("HARNESS_KANBAN_DATABASE_URL", "postgres://db/team")],
    );
    let stderr = String::from_utf8(output.stderr).unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("team database"), "{stderr}");
    assert!(stderr.contains("libsql://"), "{stderr}");
    assert!(
        !data.join("kanban.sqlite3").exists(),
        "it refused before opening any database"
    );
}
