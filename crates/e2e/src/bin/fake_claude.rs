//! A stand-in for `claude` in tests: it speaks `--output-format stream-json` and acts on what the prompt says.
//!
//! It reads the prompt from stdin. A line `fake-claude: <mode>` in it picks what the fake does:
//!
//! - `commit` (the default): reports its arguments and environment, then commits a file with the `Kanban-Ticket` and
//!   `Kanban-Job` trailers it finds in the prompt (no trailers, no commit) and finishes with a `result`.
//! - `sleep`: reports its process id and the id of a child it starts, then sleeps until it is killed.
//! - `silent`: says it cannot log in on stderr and exits 1 without a `result`.
//! - `error`: finishes with an error `result`.

use std::io::Read;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

/// How long `commit` waits before it finishes, so a test can see a job that is still running.
const PAUSE: Duration = Duration::from_millis(600);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("2.1.337 (fake-claude)");

            ExitCode::SUCCESS
        }
        Some("--child") => sleep_forever(),
        _ => run(&args),
    }
}

fn say(line: &Value) {
    println!("{line}");
}

fn message(text: &str) {
    say(&json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } }));
}

fn finish(is_error: bool, text: &str) {
    say(&json!({
        "type": "result",
        "subtype": if is_error { "error_during_execution" } else { "success" },
        "is_error": is_error,
        "result": text,
        "duration_ms": 600,
        "num_turns": 2,
        "total_cost_usd": 0.01,
        "usage": { "input_tokens": 100, "output_tokens": 50 }
    }));
}

fn sleep_forever() -> ! {
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn run(args: &[String]) -> ExitCode {
    let mut prompt = String::new();
    let _ = std::io::stdin().read_to_string(&mut prompt);

    say(&json!({ "type": "system", "subtype": "init", "model": "fake" }));

    let mode = prompt
        .lines()
        .find_map(|line| line.strip_prefix("fake-claude: "))
        .unwrap_or("commit")
        .trim()
        .to_owned();

    match mode.as_str() {
        "sleep" => sleep(),
        "silent" => {
            eprintln!("fake claude: not logged in");

            ExitCode::FAILURE
        }
        "error" => {
            finish(true, "the fake agent gave up");

            ExitCode::SUCCESS
        }
        _ => commit(args, &prompt),
    }
}

/// Reports its process id and its child's, then waits to be stopped.
fn sleep() -> ! {
    let mut child = Command::new(std::env::current_exe().expect("the fake's own path"))
        .arg("--child")
        .stdin(Stdio::null())
        .spawn()
        .expect("start the child");

    message(&format!("pids {} {}", std::process::id(), child.id()));

    // The child never ends on its own, so this waits until the fake is stopped.
    let _ = child.wait();

    sleep_forever()
}

fn commit(args: &[String], prompt: &str) -> ExitCode {
    message(&format!("argv: {}", args.join(" ")));

    let mut names: Vec<String> = std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    message(&format!("env: {}", names.join(",")));

    say(&json!({
        "type": "assistant",
        "message": { "content": [{ "type": "tool_use", "name": "Bash", "input": { "command": "git commit" } }] }
    }));

    std::thread::sleep(PAUSE);

    let trailers: Vec<&str> = prompt
        .lines()
        .filter(|line| line.starts_with("Kanban-Ticket: ") || line.starts_with("Kanban-Job: "))
        .collect();

    if trailers.is_empty() {
        finish(false, "looked and changed nothing");

        return ExitCode::SUCCESS;
    }

    if let Err(error) = commit_with(&trailers.join("\n")) {
        eprintln!("fake claude: {error}");

        return ExitCode::FAILURE;
    }

    finish(false, "committed the fake change");

    ExitCode::SUCCESS
}

fn commit_with(trailers: &str) -> Result<(), String> {
    std::fs::write("fake.txt", "fake change\n").map_err(|error| error.to_string())?;

    git(&["add", "fake.txt"])?;
    git(&[
        "-c",
        "user.name=Fake Claude",
        "-c",
        "user.email=fake@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "-m",
        "fake change",
        "-m",
        trailers,
    ])
}

fn git(args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;

    if output.status.success() {
        Ok(())
    } else {
        Err(format!("git {args:?}: {}", String::from_utf8_lossy(&output.stderr)))
    }
}
