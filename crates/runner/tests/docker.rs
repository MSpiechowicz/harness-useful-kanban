//! A docker job's container against a real docker daemon: the agent commits through the read-only git folder,
//! cannot change what the runner's own git trusts, and reaches the board only through the relay.
//!
//! Opt-in, because it needs docker and an agent image: set `HARNESS_KANBAN_DOCKER_TESTS=1` and
//! `HARNESS_KANBAN_DOCKER_IMAGE` (for example `harness-useful-cli-claude:2.1.346`, built by
//! `scripts/build-cli-image.sh`). Linux only: the git folder is mounted at its own path there.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use harness_useful_runner::docker::{self, GitMounts, RunSpec};
use harness_useful_runner::git::{Cleanup, Worktree};
use harness_useful_runner::relay::{BOARD_HOST, Relay};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// The image to run, when the opt-in variables are set.
fn image() -> Option<String> {
    if std::env::var("HARNESS_KANBAN_DOCKER_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set HARNESS_KANBAN_DOCKER_TESTS=1 and HARNESS_KANBAN_DOCKER_IMAGE to run it");

        return None;
    }

    Some(std::env::var("HARNESS_KANBAN_DOCKER_IMAGE").expect("HARNESS_KANBAN_DOCKER_IMAGE names the agent image"))
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A stand-in daemon that records the first line and the Host header of every request and answers 200.
async fn stand_in_daemon() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);

    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let record = Arc::clone(&record);

            tokio::spawn(async move {
                let mut buffer = vec![0u8; 16 * 1024];
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buffer[..read]).to_string();
                let first = text.lines().next().unwrap_or_default().to_owned();
                let host = text
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("host:")
                            .map(|h| h.trim().to_owned())
                    })
                    .unwrap_or_default();
                record.lock().unwrap().push(format!("{first} host={host}"));

                let body = "{\"ok\":true}";
                let _ = socket
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });

    (address, seen)
}

/// What the container does: commit, try every write the read-only mounts must stop, and call the board.
const SCRIPT: &str = r#"
set -u
common="$1"
admin="$2"
board="$3"
echo work > from-container.txt
git add from-container.txt && git commit -q -m "from the container" && echo COMMIT_OK
for target in "$common/config" "$common/hooks/post-checkout" "$common/info/attributes" "$admin/commondir" "$admin/gitdir"; do
    if ( : >> "$target" ) 2>/dev/null; then echo "WROTE $target"; else echo "REFUSED $target"; fi
done
curl -s -o /dev/null -w 'MCP %{http_code}\n' -X POST -H 'content-type: application/json' -d '{}' "$board/mcp"
curl -s -o /dev/null -w 'API %{http_code}\n' -X POST -d '{}' "$board/api/board"
"#;

#[tokio::test]
async fn a_container_commits_through_the_read_only_git_folder_and_reaches_the_board_only_through_the_relay() {
    let Some(image) = image() else { return };

    // Under target/, not the system temp folder: the docker daemon must see the paths (a private /tmp hides them).
    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let root = root.path().canonicalize().unwrap();
    let repo = root.join("repo");
    let work_dir = root.join("work");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&work_dir).unwrap();

    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "Docker Test"]);
    git(&repo, &["config", "user.email", "docker-test@example.invalid"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-q", "-m", "start"]);
    let config_before = std::fs::read(repo.join(".git/config")).unwrap();

    // PATH and HOME, as the runner's allowlist gives them: docker finds its context (Docker Desktop's) through HOME.
    let env: Vec<(OsString, OsString)> = ["PATH", "HOME"]
        .into_iter()
        .filter_map(|name| Some((name.into(), std::env::var_os(name)?)))
        .collect();
    let worktree = Worktree::add(&repo, &work_dir, 7, "kanban/7", "main", &env)
        .await
        .unwrap();

    // The relay on the bridge gateway, forwarding to the stand-in daemon.
    let (daemon, seen) = stand_in_daemon().await;
    let (bind, target) = docker::relay_address(Path::new("docker"), &env).await;
    let relay = Relay::start(bind, BOARD_HOST, &daemon).await.unwrap();

    let mounts = GitMounts::for_worktree(worktree.common_dir(), worktree.admin_dir()).unwrap();
    let (author, email) = worktree.identity().await;
    let literal_env = docker::git_env(author.as_deref(), email.as_deref());
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let name = docker::container_name(7);
    let agent_args: Vec<String> = vec![
        "-c".into(),
        SCRIPT.into(),
        "script".into(),
        worktree.common_dir().display().to_string(),
        worktree.admin_dir().display().to_string(),
        relay.url(),
    ];
    let spec = RunSpec {
        image: &image,
        name: &name,
        worktree: worktree.path(),
        home: &home,
        git: Some(&mounts),
        add_host: Some((BOARD_HOST, target)),
        env_names: &[],
        literal_env: &literal_env,
        agent: "sh",
        agent_args: &agent_args,
    };
    let args = docker::run_args(&spec).unwrap();

    let output = tokio::process::Command::new("docker")
        .args(&args)
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "docker run failed:\n{stdout}\n{stderr}");
    eprintln!("container stderr:\n{stderr}");

    // The commit landed on the host's branch, with the repository's identity.
    assert!(stdout.contains("COMMIT_OK"), "{stdout}\n{stderr}");
    let host_head = git(&repo, &["rev-parse", "refs/heads/kanban/7"]);
    assert_eq!(worktree.head().await.unwrap(), host_head);
    assert_eq!(
        git(&repo, &["log", "-1", "--format=%an <%ae> %s", "kanban/7"]),
        "Docker Test <docker-test@example.invalid> from the container"
    );

    // Nothing the runner's git trusts could be written.
    assert!(!stdout.contains("WROTE"), "{stdout}");
    assert_eq!(stdout.matches("REFUSED").count(), 5, "{stdout}");
    assert_eq!(std::fs::read(repo.join(".git/config")).unwrap(), config_before);

    // The board answered /mcp through the relay with the daemon's own Host; /api never reached it.
    assert!(stdout.contains("MCP 200"), "{stdout}\n{stderr}");
    assert!(stdout.contains("API 404"), "{stdout}");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen, vec![format!("POST /mcp HTTP/1.1 host={daemon}")]);

    worktree.after_container(mounts.config_worktree_existed());
    drop(relay);

    match worktree.finish().await {
        Cleanup::Removed => {}
        other => panic!("the worktree should be removed, it was {other:?}"),
    }
}
