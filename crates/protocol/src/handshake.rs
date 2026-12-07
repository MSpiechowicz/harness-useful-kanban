use serde::{Deserialize, Serialize};

use crate::harness::RuntimeKind;
use crate::version::{ACCEPTED_MAJORS, PROTOCOL_VERSION, ProtocolVersion};

/// A CLI the runner found on its machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliInfo {
    pub name: String,
    pub version: String,
    pub logged_in: bool,
}

/// What a runner can do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub clis: Vec<CliInfo>,
    pub labels: Vec<String>,
    /// How many jobs the runner runs at once.
    pub slots: u32,
    /// Where the runner runs jobs; a runner that does not say (an older one) offers plain processes.
    #[serde(default = "default_runtimes")]
    pub runtimes: Vec<RuntimeKind>,
}

fn default_runtimes() -> Vec<RuntimeKind> {
    vec![RuntimeKind::Process]
}

/// The first message of a runner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerHello {
    pub protocol: ProtocolVersion,
    pub runner_version: String,
    pub capabilities: Capabilities,
}

/// The daemon's answer when it accepts the runner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonWelcome {
    pub protocol: ProtocolVersion,
    pub daemon_version: String,
}

/// The daemon's answer when it refuses the runner's protocol version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub runner_protocol: ProtocolVersion,
    pub daemon_accepts: ProtocolVersion,
    pub daemon_version: String,
    pub message: String,
}

/// Accepts `offered` when its major is one this build accepts, and returns the version the two sides speak.
/// Otherwise returns a [`Refusal`] that names both versions and says which side to update.
pub fn negotiate(offered: ProtocolVersion, daemon_version: &str) -> Result<ProtocolVersion, Refusal> {
    if ACCEPTED_MAJORS.contains(&offered.major) {
        return Ok(PROTOCOL_VERSION);
    }

    let side = if offered.major < *ACCEPTED_MAJORS.start() {
        "the runner"
    } else {
        "the daemon"
    };

    Err(Refusal {
        runner_protocol: offered,
        daemon_accepts: PROTOCOL_VERSION,
        daemon_version: daemon_version.to_owned(),
        message: format!(
            "The runner speaks protocol {offered}, the daemon {daemon_version} speaks {PROTOCOL_VERSION}. Update {side}."
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_major_is_accepted() {
        let offered = ProtocolVersion { major: 1, minor: 7 };

        assert_eq!(negotiate(offered, "1.2.3"), Ok(PROTOCOL_VERSION));
    }

    #[test]
    fn other_major_is_refused_with_both_versions() {
        let offered = ProtocolVersion { major: 2, minor: 0 };
        let refusal = negotiate(offered, "1.2.3").unwrap_err();

        assert_eq!(refusal.runner_protocol, offered);
        assert_eq!(refusal.daemon_accepts, PROTOCOL_VERSION);
        assert!(refusal.message.contains("2.0"));
        assert!(refusal.message.contains("1.0"));
    }
}
