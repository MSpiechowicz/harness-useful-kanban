//! What a job runs on: the coding CLI (harness), how hard it thinks (effort) and where it runs (runtime).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The text is not the wire name of the kind of value that was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownName {
    pub kind: &'static str,
    pub name: String,
}

impl fmt::Display for UnknownName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown {} `{}`", self.kind, self.name)
    }
}

impl std::error::Error for UnknownName {}

/// A coding CLI a job runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Claude,
    Codex,
    Gemini,
    Vibe,
    Opencode,
}

impl Harness {
    pub const ALL: [Harness; 5] = [
        Harness::Claude,
        Harness::Codex,
        Harness::Gemini,
        Harness::Vibe,
        Harness::Opencode,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Vibe => "vibe",
            Self::Opencode => "opencode",
        }
    }
}

impl fmt::Display for Harness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Harness {
    type Err = UnknownName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|harness| harness.as_str() == text)
            .ok_or_else(|| UnknownName {
                kind: "harness",
                name: text.to_owned(),
            })
    }
}

/// How hard the model thinks, as Claude Code's `--effort` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub const ALL: [Effort; 5] = [Effort::Low, Effort::Medium, Effort::High, Effort::Xhigh, Effort::Max];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

impl fmt::Display for Effort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Effort {
    type Err = UnknownName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|effort| effort.as_str() == text)
            .ok_or_else(|| UnknownName {
                kind: "effort",
                name: text.to_owned(),
            })
    }
}

/// The kind of place a runner runs jobs in; what a runner offers and what a job needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeKind {
    Process,
    Docker,
}

impl RuntimeKind {
    pub const ALL: [RuntimeKind; 2] = [RuntimeKind::Process, RuntimeKind::Docker];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Process => "process",
            Self::Docker => "docker",
        }
    }
}

impl fmt::Display for RuntimeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RuntimeKind {
    type Err = UnknownName;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| UnknownName {
                kind: "runtime",
                name: text.to_owned(),
            })
    }
}

/// Where one job runs: a plain process on the runner's machine, or a container of `image`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Runtime {
    Process,
    Docker { image: String },
}

impl Runtime {
    pub fn kind(&self) -> RuntimeKind {
        match self {
            Self::Process => RuntimeKind::Process,
            Self::Docker { .. } => RuntimeKind::Docker,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_through_text_and_json() {
        for harness in Harness::ALL {
            assert_eq!(harness.as_str().parse::<Harness>(), Ok(harness));
            assert_eq!(
                serde_json::to_string(&harness).unwrap(),
                format!("\"{}\"", harness.as_str())
            );
        }

        for effort in Effort::ALL {
            assert_eq!(effort.as_str().parse::<Effort>(), Ok(effort));
            assert_eq!(
                serde_json::from_str::<Effort>(&format!("\"{}\"", effort.as_str())).unwrap(),
                effort
            );
        }

        for kind in RuntimeKind::ALL {
            assert_eq!(kind.as_str().parse::<RuntimeKind>(), Ok(kind));
            assert_eq!(serde_json::to_string(&kind).unwrap(), format!("\"{}\"", kind.as_str()));
        }
    }

    #[test]
    fn an_unknown_name_is_an_error() {
        assert!("extreme".parse::<Effort>().is_err());
        assert!("podman".parse::<RuntimeKind>().is_err());
        assert!("cursor".parse::<Harness>().is_err());
    }

    #[test]
    fn runtime_is_tagged_by_kind() {
        let process = serde_json::to_value(Runtime::Process).unwrap();
        let docker = serde_json::to_value(Runtime::Docker {
            image: "rust:1".to_owned(),
        })
        .unwrap();

        assert_eq!(process, serde_json::json!({ "kind": "process" }));
        assert_eq!(docker, serde_json::json!({ "kind": "docker", "image": "rust:1" }));
        assert_eq!(
            serde_json::from_value::<Runtime>(docker).unwrap().kind(),
            RuntimeKind::Docker
        );
    }
}
