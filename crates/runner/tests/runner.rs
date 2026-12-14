//! The runner against a stand-in for the daemon: what it sends, how it takes refusals, and how it answers a job it
//! cannot run. The real daemon is exercised by the `e2e` crate.

use std::ffi::OsString;
use std::net::SocketAddr;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use harness_useful_runner::{DaemonUrl, Floor, RunError, Settings, TokenSource};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http;
use tokio_tungstenite::{WebSocketStream, accept_hdr_async};

const TOKEN: &str = "5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e5ca1ab1e";

const WAIT: Duration = Duration::from_secs(10);

/// What the stand-in saw in the upgrade request.
#[derive(Debug, Default, Clone)]
struct Seen {
    authorization: Option<String>,
    origin: Option<String>,
    path: String,
}

struct Mock {
    listener: TcpListener,
    addr: SocketAddr,
}

impl Mock {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        Self { listener, addr }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Accepts one connection and upgrades it, or answers the upgrade with `status`.
    async fn accept(&self, status: Option<u16>) -> (Option<WebSocketStream<TcpStream>>, Seen) {
        let (stream, _) = timeout(WAIT, self.listener.accept()).await.unwrap().unwrap();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let record = Arc::clone(&seen);

        let callback = move |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
            let header = |name: &str| {
                request
                    .headers()
                    .get(name)
                    .map(|value| value.to_str().unwrap().to_owned())
            };

            *record.lock().unwrap() = Seen {
                authorization: header("authorization"),
                origin: header("origin"),
                path: request.uri().path().to_owned(),
            };

            match status {
                Some(status) => Err(http::Response::builder().status(status).body(None).unwrap()),
                None => Ok(response),
            }
        };

        let socket = accept_hdr_async(stream, callback).await.ok();
        let seen = seen.lock().unwrap().clone();

        (socket, seen)
    }
}

fn settings(mock: &Mock, claude: &str, work_dir: &TempDir) -> Settings {
    // No docker on purpose: these tests expect a process-only runner.
    settings_with_docker(mock, claude, "/no/such/docker", work_dir)
}

fn settings_with_docker(mock: &Mock, claude: &str, docker: &str, work_dir: &TempDir) -> Settings {
    Settings {
        id: None,
        daemon: DaemonUrl::parse(&mock.url()).unwrap(),
        token: TokenSource::Value(TOKEN.to_owned()),
        codex: "/missing-codex".into(),
        claude: claude.into(),
        docker: docker.into(),
        slots: 1,
        recheck: Duration::ZERO,
        labels: Vec::new(),
        work_dir: work_dir.path().to_owned(),
        floor: Floor::default(),
        env: Vec::new(),
    }
}

/// A program that exits successfully for `--version`, so the runner offers claude.
fn some_program() -> &'static str {
    env!("CARGO_BIN_EXE_harness-useful-runner")
}

async fn read_json(socket: &mut WebSocketStream<TcpStream>) -> Value {
    loop {
        let message = timeout(WAIT, socket.next()).await.unwrap().unwrap().unwrap();

        if let Message::Text(text) = message {
            return serde_json::from_str(text.as_str()).unwrap();
        }
    }
}

async fn write_json(socket: &mut WebSocketStream<TcpStream>, value: &Value) {
    socket.send(Message::text(value.to_string())).await.unwrap();
}

fn welcome() -> Value {
    json!({ "type": "welcome", "protocol": { "major": 1, "minor": 0 }, "daemon_version": "0.0.0-test" })
}

/// A welcome from a daemon that speaks protocol 1.`minor`.
#[cfg(unix)]
fn welcome_minor(minor: u32) -> Value {
    json!({ "type": "welcome", "protocol": { "major": 1, "minor": minor }, "daemon_version": "0.0.0-test" })
}

fn start(job_id: i64, harness: &str, runtime: Value) -> Value {
    json!({
        "type": "start", "job_id": job_id, "key": "#1/dev/r1",
        "ticket": { "id": 1, "title": "t", "description": "" },
        "role": "backend", "harness": harness, "runtime": runtime,
        "repo": "/nowhere", "base_ref": "main", "branch": "kanban/1",
        "limits": { "timeout_secs": 60 }
    })
}

/// Runs the runner in the background; send on the returned channel to stop it.
fn spawn_runner(settings: Settings) -> (tokio::task::JoinHandle<Result<(), RunError>>, oneshot::Sender<()>) {
    let (stop, stopped) = oneshot::channel::<()>();
    let handle = tokio::spawn(harness_useful_runner::run(settings, async move {
        let _ = stopped.await;
    }));

    (handle, stop)
}

#[tokio::test]
async fn it_connects_with_the_bearer_token_and_no_origin_and_says_hello() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let (runner, stop) = spawn_runner(settings(&mock, some_program(), &work));

    let (socket, seen) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    assert_eq!(seen.path, "/runner");
    assert_eq!(seen.authorization.as_deref(), Some(format!("Bearer {TOKEN}").as_str()));
    assert_eq!(seen.origin, None);

    let hello = read_json(&mut socket).await;

    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["protocol"], json!({ "major": 1, "minor": 1 }));
    assert_eq!(hello["capabilities"]["slots"], 1);
    assert_eq!(hello["capabilities"]["runtimes"], json!(["process"]));
    assert_eq!(hello["capabilities"]["clis"][0]["name"], "claude");

    stop.send(()).unwrap();

    assert!(timeout(WAIT, runner).await.unwrap().unwrap().is_ok());
}

#[tokio::test]
async fn the_slots_flag_is_advertised_in_the_hello() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let mut settings = settings(&mock, some_program(), &work);
    settings.slots = 3;
    let (runner, stop) = spawn_runner(settings);

    let (socket, _) = mock.accept(None).await;
    let hello = read_json(&mut socket.unwrap()).await;

    assert_eq!(hello["capabilities"]["slots"], 3);

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[tokio::test]
async fn the_labels_are_advertised_in_the_hello() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let mut settings = settings(&mock, some_program(), &work);
    settings.labels = vec!["gpu".to_owned(), "gemini-login".to_owned()];
    let (runner, stop) = spawn_runner(settings);

    let (socket, _) = mock.accept(None).await;
    let hello = read_json(&mut socket.unwrap()).await;

    assert_eq!(hello["capabilities"]["labels"], json!(["gpu", "gemini-login"]));

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_claude_that_cannot_run_is_not_offered() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let (runner, stop) = spawn_runner(settings(&mock, "/no/such/claude", &work));

    let (socket, _) = mock.accept(None).await;
    let hello = read_json(&mut socket.unwrap()).await;

    assert_eq!(hello["capabilities"]["clis"], json!([]));

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_start_for_a_harness_or_runtime_it_does_not_offer_is_answered_with_an_error() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let (runner, stop) = spawn_runner(settings(&mock, some_program(), &work));

    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    read_json(&mut socket).await;
    write_json(&mut socket, &welcome()).await;

    write_json(&mut socket, &start(7, "codex", json!({ "kind": "process" }))).await;

    assert_eq!(
        read_json(&mut socket).await,
        json!({ "type": "error", "job_id": 7, "message": "this runner does not offer codex" })
    );

    write_json(
        &mut socket,
        &start(8, "claude", json!({ "kind": "docker", "image": "rust:1" })),
    )
    .await;

    assert_eq!(
        read_json(&mut socket).await,
        json!({ "type": "error", "job_id": 8, "message": "this runner does not offer docker" })
    );

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

/// A program that answers `version` the way a docker daemon does, so the runner offers the docker runtime.
#[cfg(unix)]
fn fake_docker(dir: &TempDir) -> String {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.path().join("fake-docker");

    std::fs::write(
        &path,
        "#!/bin/sh\ncase \"$1\" in\n  version) echo 27.0.0-fake ;;\nesac\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();

    path.to_str().unwrap().to_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn a_runner_that_found_docker_offers_it_and_takes_a_docker_job() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let docker = fake_docker(&work);
    let (runner, stop) = spawn_runner(settings_with_docker(&mock, some_program(), &docker, &work));

    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    let hello = read_json(&mut socket).await;

    assert_eq!(hello["capabilities"]["runtimes"], json!(["process", "docker"]));

    write_json(&mut socket, &welcome()).await;

    // A docker job is taken (not refused): it fails later, because /nowhere is no repository, like a process job.
    write_json(
        &mut socket,
        &start(10, "claude", json!({ "kind": "docker", "image": "rust:1" })),
    )
    .await;

    let reply = read_json(&mut socket).await;

    assert_eq!(reply["type"], "error");
    assert_eq!(reply["job_id"], 10);
    assert!(reply["message"].as_str().unwrap().contains("/nowhere"), "{reply}");

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

/// A docker that answers `version` only while the file `docker-up` exists in `dir`, and logs each `ps` (the sweep of
/// leftover containers) to `docker-ps.log`, so a test can bring docker up and down.
#[cfg(unix)]
fn switchable_docker(dir: &TempDir) -> String {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.path().join("switchable-docker");
    let up = dir.path().join("docker-up");
    let log = dir.path().join("docker-ps.log");

    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\ncase \"$1\" in\n  version) [ -e '{}' ] || exit 1; echo 27.0.0-fake ;;\n  ps) echo ps >> '{}' ;;\nesac\nexit 0\n",
            up.display(),
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();

    path.to_str().unwrap().to_owned()
}

/// The runtimes of a `hello` or `capabilities` message.
#[cfg(unix)]
fn runtimes(message: &Value) -> Value {
    message["capabilities"]["runtimes"].clone()
}

#[cfg(unix)]
#[tokio::test]
async fn docker_that_comes_and_goes_is_told_to_a_daemon_that_takes_capabilities() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let docker = switchable_docker(&work);
    let up = work.path().join("docker-up");
    let settings = Settings {
        recheck: Duration::from_millis(150),
        ..settings_with_docker(&mock, some_program(), &docker, &work)
    };
    let (runner, stop) = spawn_runner(settings);

    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    let hello = read_json(&mut socket).await;

    assert_eq!(runtimes(&hello), json!(["process"]));

    write_json(&mut socket, &welcome_minor(1)).await;

    // Before docker is up a docker job is refused.
    write_json(
        &mut socket,
        &start(1, "claude", json!({ "kind": "docker", "image": "rust:1" })),
    )
    .await;

    let refused = read_json(&mut socket).await;

    assert_eq!(refused["message"], "this runner does not offer docker");

    std::fs::write(&up, "").unwrap();

    let update = read_json(&mut socket).await;

    assert_eq!(update["type"], "capabilities");
    assert_eq!(runtimes(&update), json!(["process", "docker"]));

    // The leftover containers were swept once, before docker was offered.
    let log = std::fs::read_to_string(work.path().join("docker-ps.log")).unwrap();

    assert_eq!(log.lines().count(), 1, "{log}");

    // The runner now takes a docker job: it fails later, because /nowhere is no repository.
    write_json(
        &mut socket,
        &start(2, "claude", json!({ "kind": "docker", "image": "rust:1" })),
    )
    .await;

    let reply = read_json(&mut socket).await;

    assert_eq!(reply["type"], "error");
    assert_eq!(reply["job_id"], 2);
    assert!(reply["message"].as_str().unwrap().contains("/nowhere"), "{reply}");

    std::fs::remove_file(&up).unwrap();

    let update = read_json(&mut socket).await;

    assert_eq!(update["type"], "capabilities");
    assert_eq!(runtimes(&update), json!(["process"]));

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn docker_that_comes_up_makes_a_runner_reconnect_to_a_daemon_of_protocol_1_0() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let docker = switchable_docker(&work);
    let settings = Settings {
        recheck: Duration::from_millis(150),
        ..settings_with_docker(&mock, some_program(), &docker, &work)
    };
    let (runner, stop) = spawn_runner(settings);

    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    assert_eq!(runtimes(&read_json(&mut socket).await), json!(["process"]));

    write_json(&mut socket, &welcome_minor(0)).await;

    std::fs::write(work.path().join("docker-up"), "").unwrap();

    // Nothing is sent that a 1.0 daemon would not know: the runner leaves, with a close.
    loop {
        match timeout(WAIT, socket.next()).await.unwrap() {
            None | Some(Err(_) | Ok(Message::Close(_))) => break,
            Some(Ok(Message::Text(text))) => panic!("a frame for a 1.0 daemon: {text}"),
            Some(Ok(_)) => {}
        }
    }

    // And comes back at once (the wait after a connection that worked is a second), offering docker.
    let (again, _) = mock.accept(None).await;
    let mut again = again.unwrap();

    assert_eq!(runtimes(&read_json(&mut again).await), json!(["process", "docker"]));

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_job_in_a_folder_that_is_not_a_repository_fails_with_a_message() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let (runner, stop) = spawn_runner(settings(&mock, some_program(), &work));

    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    read_json(&mut socket).await;
    write_json(&mut socket, &welcome()).await;
    write_json(&mut socket, &start(9, "claude", json!({ "kind": "process" }))).await;

    let reply = read_json(&mut socket).await;

    assert_eq!(reply["type"], "error");
    assert_eq!(reply["job_id"], 9);
    assert!(reply["message"].as_str().unwrap().contains("/nowhere"));

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_clone_job_the_runner_refuses_fails_before_any_clone_is_made() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let (runner, stop) = spawn_runner(settings(&mock, some_program(), &work));

    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    read_json(&mut socket).await;
    write_json(&mut socket, &welcome()).await;

    // A URL with credentials, then a key that climbs out of the clones folder, then a token it cannot resolve.
    let refused = [
        (
            "https://user:secret@github.com/o/r",
            "github.com/o/r",
            "",
            "credentials",
        ),
        ("https://github.com/o/r", "github.com/../../etc", "", "key"),
        (
            "https://github.com/o/r",
            "github.com/o/r",
            "env://NOT_IN_RUNNER_ENV",
            "env://NOT_IN_RUNNER_ENV",
        ),
    ];

    for (index, (url, key, token, expected)) in refused.into_iter().enumerate() {
        let mut job = start(20 + index as i64, "claude", json!({ "kind": "process" }));

        job["repo"] = json!("");
        job["clone"] = json!({ "url": url, "key": key, "base_branch": "main", "token": token, "push": true });
        write_json(&mut socket, &job).await;

        let reply = read_json(&mut socket).await;

        assert_eq!(reply["type"], "error", "{reply}");
        assert!(reply["message"].as_str().unwrap().contains(expected), "{reply}");
        assert!(!reply["message"].as_str().unwrap().contains("secret"), "{reply}");
    }

    assert!(!work.path().join(".repos").exists());

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

/// Runs git in `dir`, as whoever the tests are.
#[cfg(unix)]
fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// The next `done` or `error` frame of a job; its events and anything else on the way are skipped.
#[cfg(unix)]
async fn read_end(socket: &mut WebSocketStream<TcpStream>) -> Value {
    loop {
        let frame = read_json(socket).await;

        if matches!(frame["type"].as_str(), Some("done" | "error")) {
            return frame;
        }
    }
}

/// A job on a forge repository: the runner clones it, the agent commits in a worktree of the clone, the runner pushes
/// the branch to the remote (a bare repository on disk) and reports done; a remote that moved on fails the next job.
#[cfg(unix)]
#[tokio::test]
async fn a_clone_job_is_worked_in_the_runners_clone_and_its_branch_is_pushed_to_the_remote() {
    use std::os::unix::fs::PermissionsExt;

    let forge = TempDir::new().unwrap();
    let remote = forge.path().join("remote.git");
    let checkout = forge.path().join("checkout");

    std::fs::create_dir(&remote).unwrap();
    std::fs::create_dir(&checkout).unwrap();
    git(&remote, &["init", "--quiet", "--bare", "--initial-branch=main"]);
    git(&checkout, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(checkout.join("README.md"), "# app\n").unwrap();
    git(&checkout, &["add", "."]);
    git(&checkout, &["commit", "--quiet", "-m", "first"]);
    git(&checkout, &["remote", "add", "origin", remote.to_str().unwrap()]);
    git(&checkout, &["push", "--quiet", "origin", "main"]);

    // An agent that commits a file of its own and says it is done.
    let bin = TempDir::new().unwrap();
    let agent = bin.path().join("claude");
    let result = r#"{"type":"result","subtype":"success","is_error":false,"result":"pushed it","duration_ms":1,"num_turns":1,"total_cost_usd":0.0,"usage":{"input_tokens":1,"output_tokens":1}}"#;

    std::fs::write(
        &agent,
        format!(
            "#!/bin/sh\ncase \"$1\" in --version) echo '2.1.337 (fake)'; exit 0;; esac\ncat > /dev/null\n\
             echo \"$$\" > from-agent.txt\ngit add from-agent.txt\n\
             git -c user.name=Agent -c user.email=agent@example.com commit -q -m agent\n\
             echo '{result}'\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let mut runner_settings = settings(&mock, agent.to_str().unwrap(), &work);

    runner_settings.env = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HARNESS_KANBAN_ALLOW_FILE_REMOTES".into(), "1".into()),
        ("FORGE_TOKEN".into(), "ghp_supersecret123".into()),
    ];

    let (runner, stop) = spawn_runner(runner_settings);
    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    read_json(&mut socket).await;
    write_json(&mut socket, &welcome()).await;

    let job = |id: i64| {
        let mut job = start(id, "claude", json!({ "kind": "process" }));

        job["repo"] = json!("");
        job["branch"] = json!("kanban/5");
        job["clone"] = json!({
            "url": format!("file://{}", remote.display()), "key": "git.example/acme/app", "base_branch": "main",
            "token": "env://FORGE_TOKEN", "token_user": "x-access-token", "push": true
        });

        job
    };

    write_json(&mut socket, &job(1)).await;

    let done = read_end(&mut socket).await;
    let pushed = git(&remote, &["rev-parse", "refs/heads/kanban/5"]);

    assert_eq!(done["type"], "done", "{done}");
    assert_eq!(done["branch"], "kanban/5");
    assert_eq!(done["head"], pushed.as_str());
    assert!(!done.to_string().contains("ghp_supersecret123"));
    assert_eq!(git(&remote, &["show", "refs/heads/kanban/5:README.md"]), "# app");
    assert!(work.path().join(".repos/git.example/acme/app/HEAD").is_file());

    // Somebody else moves the branch on the remote; this runner's copy cannot fast-forward it.
    git(&checkout, &["checkout", "--quiet", "-B", "kanban/5", "main"]);
    std::fs::write(checkout.join("theirs.txt"), "theirs").unwrap();
    git(&checkout, &["add", "."]);
    git(&checkout, &["commit", "--quiet", "-m", "theirs"]);
    git(&checkout, &["push", "--quiet", "--force", "origin", "kanban/5"]);
    let theirs = git(&checkout, &["rev-parse", "HEAD"]);

    write_json(&mut socket, &job(2)).await;

    let failed = read_end(&mut socket).await;
    let message = failed["message"].as_str().unwrap();

    assert_eq!(failed["type"], "error", "{failed}");
    assert!(message.starts_with("pushing kanban/5 to file://"), "{message}");
    assert!(!message.contains("ghp_supersecret123"), "{message}");
    assert_eq!(git(&remote, &["rev-parse", "refs/heads/kanban/5"]), theirs);

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_dropped_connection_is_retried() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let (runner, stop) = spawn_runner(settings(&mock, some_program(), &work));

    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    read_json(&mut socket).await;
    write_json(&mut socket, &welcome()).await;
    drop(socket);

    // The wait after a connection that worked is one second.
    let (again, _) = mock.accept(None).await;

    assert!(again.is_some());

    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_refusal_ends_the_runner_with_the_daemons_message() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let (runner, _stop) = spawn_runner(settings(&mock, some_program(), &work));

    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();

    read_json(&mut socket).await;
    write_json(
        &mut socket,
        &json!({
            "type": "refusal",
            "runner_protocol": { "major": 1, "minor": 0 },
            "daemon_accepts": { "major": 2, "minor": 0 },
            "daemon_version": "9.9.9",
            "message": "The runner speaks protocol 1.0, the daemon 9.9.9 speaks 2.0. Update the runner."
        }),
    )
    .await;

    let error = timeout(WAIT, runner).await.unwrap().unwrap().unwrap_err();

    assert!(matches!(error, RunError::Refused(_)));
    assert!(error.to_string().contains("Update the runner"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_work_folder_locked_by_another_runner_ends_this_one_before_it_connects() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let _held = harness_useful_runner::lock::acquire(work.path()).unwrap();

    let (runner, _stop) = spawn_runner(settings(&mock, some_program(), &work));

    let error = timeout(WAIT, runner).await.unwrap().unwrap().unwrap_err();
    assert!(matches!(error, RunError::WorkDir(_)), "{error}");
    assert!(error.to_string().contains("locked by another runner"), "{error}");
}

#[tokio::test]
async fn a_rejected_token_ends_the_runner() {
    for status in [401, 403] {
        let mock = Mock::start().await;
        let work = TempDir::new().unwrap();
        let (runner, _stop) = spawn_runner(settings(&mock, some_program(), &work));

        mock.accept(Some(status)).await;

        let error = timeout(WAIT, runner).await.unwrap().unwrap().unwrap_err();

        assert!(error.to_string().contains(&status.to_string()), "{error}");
    }
}

async fn run_binary(arguments: &[&str], mock: Option<&Mock>) -> (Option<i32>, String) {
    let mut command = tokio::process::Command::new(some_program());

    command
        .args(arguments)
        .env_remove("HARNESS_KANBAN_TOKEN")
        .env_remove("HARNESS_KANBAN_URL")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    if let Some(mock) = mock {
        command.arg("--daemon").arg(mock.url());
    }

    let output = timeout(WAIT, command.output()).await.unwrap().unwrap();

    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Runs `harness-useful-runner run` against the stand-in with a token file, and returns its exit code and stderr.
async fn run_against(mock: &Mock) -> (Option<i32>, String) {
    let dir = TempDir::new().unwrap();
    let token_file = dir.path().join("token");
    let work_dir = dir.path().join("work");
    std::fs::write(&token_file, TOKEN).unwrap();

    run_binary(
        &[
            "run",
            "--token-file",
            token_file.to_str().unwrap(),
            "--work-dir",
            work_dir.to_str().unwrap(),
        ],
        Some(mock),
    )
    .await
}

#[tokio::test]
async fn the_program_exits_1_when_the_daemon_rejects_its_token() {
    let mock = Mock::start().await;

    let server = async { mock.accept(Some(401)).await };
    let ((code, stderr), _) = tokio::join!(run_against(&mock), server);

    assert_eq!(code, Some(1));
    assert!(stderr.contains("rejected the token"), "{stderr}");
}

#[tokio::test]
async fn the_program_exits_1_on_a_refusal_without_printing_the_token() {
    let mock = Mock::start().await;

    let server = async {
        let (socket, _) = mock.accept(None).await;
        let mut socket = socket.unwrap();

        read_json(&mut socket).await;
        write_json(
            &mut socket,
            &json!({
                "type": "refusal",
                "runner_protocol": { "major": 1, "minor": 0 },
                "daemon_accepts": { "major": 2, "minor": 0 },
                "daemon_version": "9.9.9",
                "message": "Update the runner."
            }),
        )
        .await;
    };
    let ((code, stderr), ()) = tokio::join!(run_against(&mock), server);

    assert_eq!(code, Some(1));
    assert!(stderr.contains("Update the runner."), "{stderr}");
    assert!(!stderr.contains(TOKEN));
}

#[tokio::test]
async fn the_program_exits_2_for_an_address_off_this_machine() {
    let (code, stderr) = run_binary(
        &[
            "run",
            "--daemon",
            "http://example.com:4327",
            "--token-file",
            "/t",
            "--work-dir",
            "/w",
        ],
        None,
    )
    .await;

    assert_eq!(code, Some(2));
    assert!(stderr.contains("not on this machine"), "{stderr}");
}

#[tokio::test]
async fn the_program_exits_2_for_a_usage_error_and_0_for_version_and_help() {
    assert_eq!(run_binary(&[], None).await.0, Some(2));
    assert_eq!(run_binary(&["run", "--nope"], None).await.0, Some(2));
    assert_eq!(run_binary(&["--version"], None).await.0, Some(0));
    assert_eq!(run_binary(&["--help"], None).await.0, Some(0));
}

/// Without a handler these signals end the program at once, leaving the agents of its jobs running.
#[cfg(unix)]
#[tokio::test]
async fn sigterm_sighup_and_sigquit_stop_the_program_cleanly() {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    for signal in [Signal::SIGTERM, Signal::SIGHUP, Signal::SIGQUIT] {
        let mock = Mock::start().await;
        let dir = TempDir::new().unwrap();
        let token_file = dir.path().join("token");
        std::fs::write(&token_file, TOKEN).unwrap();

        let mut program = tokio::process::Command::new(some_program())
            .args(["run", "--token-file"])
            .arg(&token_file)
            .arg("--work-dir")
            .arg(dir.path().join("work"))
            .arg("--daemon")
            .arg(mock.url())
            .env_remove("HARNESS_KANBAN_TOKEN")
            .env_remove("HARNESS_KANBAN_URL")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();

        // Once it has said hello it is running, with its signal handlers in place.
        let (socket, _) = mock.accept(None).await;
        let mut socket = socket.unwrap();

        read_json(&mut socket).await;
        write_json(&mut socket, &welcome()).await;

        kill(Pid::from_raw(program.id().unwrap().try_into().unwrap()), signal).unwrap();

        let status = timeout(WAIT, program.wait()).await.unwrap().unwrap();

        assert_eq!(status.code(), Some(0), "{signal}: {status}");
    }
}

#[test]
fn a_settings_value_does_not_print_the_token() {
    let settings = Settings {
        id: None,
        daemon: DaemonUrl::parse("http://127.0.0.1:1").unwrap(),
        token: TokenSource::Value(TOKEN.to_owned()),
        codex: "/missing-codex".into(),
        claude: "claude".into(),
        docker: "docker".into(),
        slots: 1,
        recheck: Duration::ZERO,
        labels: Vec::new(),
        work_dir: "/w".into(),
        floor: Floor::default(),
        env: vec![(OsString::from("A"), OsString::from("b"))],
    };

    assert!(!format!("{settings:?}").contains(TOKEN));
}

#[cfg(unix)]
#[tokio::test]
async fn codex_and_claude_are_offered_together_and_codex_reports_a_masked_result() {
    use std::os::unix::fs::PermissionsExt;
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let repo = TempDir::new().unwrap();
    git(repo.path(), &["init", "--quiet", "--initial-branch=main"]);
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "first",
        ],
    );
    let codex = work.path().join("codex");
    std::fs::write(
        &codex,
        r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then echo 'codex-cli 0.177.4'; exit 0; fi
test "$1" = exec
test -z "${ANTHROPIC_API_KEY:-}"
test "$CODEX_API_KEY" = test-codex-key
grep -q 'Ticket #1'
echo '{"type":"item.completed","item":{"type":"agent_message","text":"done test-codex-key"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":3}}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut config = settings(&mock, some_program(), &work);
    config.codex = codex;
    config.env = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap()),
        ("ANTHROPIC_API_KEY".into(), "test-claude-key".into()),
        ("CODEX_API_KEY".into(), "test-codex-key".into()),
    ];
    let (runner, stop) = spawn_runner(config);
    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();
    let hello = read_json(&mut socket).await;
    let clis = &hello["capabilities"]["clis"];
    assert_eq!(clis[0]["name"], "claude");
    assert_eq!(clis[1]["name"], "codex");
    assert_eq!(clis[1]["version"], "0.177.4");
    write_json(&mut socket, &welcome()).await;
    let mut job = start(31, "codex", json!({"kind":"process"}));
    job["repo"] = json!(repo.path());
    write_json(&mut socket, &job).await;
    let result = read_end(&mut socket).await;
    assert_eq!(result["type"], "done", "{result}");
    assert_eq!(result["summary"], "done ***");
    assert_eq!(result["usage"]["input_tokens"], 5);
    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn docker_codex_uses_a_private_chatgpt_snapshot_and_removes_it_after_the_job() {
    let mock = Mock::start().await;
    let work = TempDir::new().unwrap();
    let repo = TempDir::new().unwrap();
    git(repo.path(), &["init", "--quiet", "--initial-branch=main"]);
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--allow-empty",
            "-qm",
            "first",
        ],
    );
    let docker = fake_docker(&work);
    std::fs::write(
        &docker,
        r#"#!/bin/sh
set -eu
case "$1" in
  version) echo 27.0.0-fake; exit 0 ;;
  run) ;;
  *) exit 0 ;;
esac
test -z "${CODEX_API_KEY:-}${HARNESS_KANBAN_CODEX_AUTH_FILE:-}"
for arg in "$@"; do
  case "$arg" in
    *sample-access*|*never-share*) exit 1 ;;
    --mount=type=bind,source=*,target=/home/agent)
      home=${arg#*source=}
      home=${home%,target=*} ;;
  esac
done
grep -q sample-access "$home/.codex/auth.json"
! grep -q never-share "$home/.codex/auth.json" || exit 1
grep -q 'Ticket #1'
echo '{"type":"item.completed","item":{"type":"agent_message","text":"done sample-access"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":3}}'
"#,
    )
    .unwrap();
    let source = work.path().join("login.json");
    std::fs::write(
        &source,
        json!({
            "auth_mode":"chatgpt","last_refresh":"2026-12-13T00:00:00Z",
            "tokens":{"access_token":"sample-access","id_token":"e30.e30.x",
                      "account_id":"sample-account","refresh_token":"never-share"}
        })
        .to_string(),
    )
    .unwrap();
    let mut config = settings_with_docker(&mock, some_program(), &docker, &work);
    config.codex = some_program().into();
    config.env = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap()),
        ("HARNESS_KANBAN_CODEX_AUTH_FILE".into(), source.into_os_string()),
    ];
    let (runner, stop) = spawn_runner(config);
    let (socket, _) = mock.accept(None).await;
    let mut socket = socket.unwrap();
    read_json(&mut socket).await;
    write_json(&mut socket, &welcome()).await;
    let mut job = start(32, "codex", json!({"kind":"docker","image":"test-codex"}));
    job["repo"] = json!(repo.path());
    write_json(&mut socket, &job).await;
    let result = read_end(&mut socket).await;
    assert_eq!(result["type"], "done", "{result}");
    assert_eq!(result["summary"], "done ***");
    assert_eq!(std::fs::read_dir(work.path().join(".homes")).unwrap().count(), 0);
    stop.send(()).unwrap();
    runner.await.unwrap().unwrap();
}
