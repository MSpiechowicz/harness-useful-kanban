//! The wire types the daemon and the runner share: the protocol version and its handshake, the messages of a runner
//! connection, the stations a card moves through, the roles that work them, what a job runs on and the key that names
//! a job.

pub mod agent;
pub mod handshake;
pub mod harness;
pub mod job_key;
pub mod role;
pub mod runner;
pub mod station;
pub mod version;

pub use agent::{AgentConfig, AgentError, McpServer};
pub use handshake::{Capabilities, CliInfo, DaemonWelcome, Refusal, RunnerHello, negotiate};
pub use harness::{Effort, Harness, Runtime, RuntimeKind, UnknownName};
pub use job_key::{InvalidJobKey, JobKey};
pub use role::{Role, UnknownRole};
pub use runner::{DaemonMessage, JobEvent, JobStart, Limits, RepoClone, RunnerMessage, TicketBrief, Usage};
pub use station::{MAX_ROUNDS, Station, UnknownStation};
pub use version::{ACCEPTED_MAJORS, PROTOCOL_VERSION, ProtocolVersion};
