//! The `harness-useful-runner` program.

use std::process::ExitCode;

use harness_useful_runner::cli::{Command, parse, usage, version_line};

#[tokio::main]
async fn main() -> ExitCode {
    let env = std::env::vars_os().collect();

    match parse(std::env::args_os().skip(1).collect(), env) {
        Ok(Command::Version) => {
            println!("{}", version_line());

            ExitCode::SUCCESS
        }
        Ok(Command::Help) => {
            println!("{}", usage());

            ExitCode::SUCCESS
        }
        Ok(Command::Run(settings)) => match harness_useful_runner::run(*settings, interrupted()).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("harness-useful-runner: {error}");

                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("harness-useful-runner: {error}\n\n{}", usage());

            ExitCode::from(2)
        }
    }
}

/// Completes on Ctrl-C or, on Unix, SIGTERM, SIGHUP (the terminal closed) or SIGQUIT, so the runner stops its agents
/// whichever way it is told to go.
async fn interrupted() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let signals = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
            signal(SignalKind::quit()),
        );

        match signals {
            (Ok(mut terminate), Ok(mut hangup), Ok(mut quit)) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                    _ = hangup.recv() => {}
                    _ = quit.recv() => {}
                }
            }
            _ => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }

    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
