//! The runner: runs agent CLIs for the daemon. For now it only reports its version.

use std::process::ExitCode;

use harness_useful_kanban_protocol::PROTOCOL_VERSION;

const VERSION: &str = env!("HARNESS_KANBAN_VERSION");

fn usage() -> String {
    format!(
        "Usage: harness-useful-runner [--version | --help]\n\nSpeaks protocol {PROTOCOL_VERSION} with harness-useful-kanban."
    )
}

fn main() -> ExitCode {
    let args: Vec<Option<String>> = std::env::args_os().skip(1).map(|arg| arg.into_string().ok()).collect();

    match args.iter().map(Option::as_deref).collect::<Vec<_>>()[..] {
        [Some("--version")] => {
            println!("harness-useful-runner {VERSION}");
            ExitCode::SUCCESS
        }
        [Some("--help")] => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{}", usage());
            ExitCode::from(2)
        }
    }
}
