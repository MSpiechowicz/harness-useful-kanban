use std::process::ExitCode;

use harness_useful_kanban::cli::{self, Command, USAGE};
use harness_useful_kanban::config::Config;
use harness_useful_kanban::server::{self, ServeError};
use tracing_subscriber::EnvFilter;

const NAME: &str = "harness-useful-kanban";

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let command = match cli::parse(&args) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("{NAME}: {error}\nTry `{NAME} --help`.");

            return ExitCode::from(2);
        }
    };

    match run(command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{NAME}: {error}");

            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<(), ServeError> {
    match command {
        Command::Version => println!("{NAME} {}", harness_useful_kanban::VERSION),
        Command::Help => print!("{USAGE}"),
        Command::Token(flags) => server::print_token(&Config::resolve(&flags, &env_var)?)?,
        Command::UserAdd(flags, username) => server::user_add(&Config::resolve(&flags, &env_var)?, &username).await?,
        Command::UserList(flags) => server::user_list(&Config::resolve(&flags, &env_var)?).await?,
        Command::Mcp(flags) => {
            init_logging();

            server::serve_mcp_stdio(Config::resolve(&flags, &env_var)?).await?;
        }
        Command::Serve(flags) => {
            init_logging();

            server::serve(Config::resolve(&flags, &env_var)?).await?;
        }
    }

    Ok(())
}

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Logs to stderr; `RUST_LOG` sets the level (default `info`, with the MCP library's per-request lines at `warn`).
fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,rmcp=warn"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}
