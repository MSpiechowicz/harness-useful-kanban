//! The wire types the daemon and the runner share: the protocol version and its handshake, the stations a card moves
//! through, the roles that work them and the key that names a job.

pub mod handshake;
pub mod job_key;
pub mod role;
pub mod station;
pub mod version;

pub use handshake::{Capabilities, CliInfo, DaemonWelcome, Refusal, RunnerHello, negotiate};
pub use job_key::{InvalidJobKey, JobKey};
pub use role::{Role, UnknownRole};
pub use station::{Station, UnknownStation};
pub use version::{ACCEPTED_MAJORS, PROTOCOL_VERSION, ProtocolVersion};
