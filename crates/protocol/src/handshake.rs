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
    /// What this runner is: `gpu`, `gemini-login`, … A role's `requires` names labels a runner must have.
    pub labels: Vec<String>,
    /// How many jobs the runner runs at once.
    pub slots: u32,
    /// Where the runner runs jobs; a runner that does not say (an older one) offers plain processes.
    #[serde(default = "default_runtimes")]
    pub runtimes: Vec<RuntimeKind>,
}

/// The longest runner label, in characters.
pub const MAX_LABEL_CHARS: usize = 64;

/// True for a label name: 1 to [`MAX_LABEL_CHARS`] characters of ASCII letters, digits and `- _ .`, not starting
/// with `-`, so it can never be read as an option.
pub fn is_valid_label(label: &str) -> bool {
    (1..=MAX_LABEL_CHARS).contains(&label.chars().count())
        && !label.starts_with('-')
        && label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn default_runtimes() -> Vec<RuntimeKind> {
    vec![RuntimeKind::Process]
}

/// The first message of a runner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerHello {
    pub protocol: ProtocolVersion,
    pub runner_version: String,
    /// What this machine is called on the board, e.g. `gpu-box`; the daemon records it on the jobs the runner
    /// takes (design 12, "where: runner"). Optional: an older runner sends none. A label's characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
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
    fn label_names_are_checked() {
        assert!(is_valid_label("gpu"));
        assert!(is_valid_label("gemini-login"));
        assert!(is_valid_label("os.linux_2"));

        assert!(!is_valid_label(""));
        assert!(!is_valid_label("-gpu"));
        assert!(!is_valid_label("has space"));
        assert!(!is_valid_label(&"x".repeat(MAX_LABEL_CHARS + 1)));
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
