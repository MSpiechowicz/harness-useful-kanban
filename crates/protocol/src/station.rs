//! The stations of the board. They live in the protocol crate, not the daemon, because a job id such as
//! `#12/dev/r2` names its station and both the daemon and the runner read and write it.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A station a card passes through, in flow order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Station {
    Backlog,
    Spec,
    Design,
    Dev,
    Test,
    Review,
    AwaitingApproval,
    Merge,
    Done,
}

/// The text is not the wire id of any station.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownStation(pub String);

impl fmt::Display for UnknownStation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown station `{}`", self.0)
    }
}

impl std::error::Error for UnknownStation {}

impl Station {
    /// Every station in flow order.
    pub const ALL: [Station; 9] = [
        Station::Backlog,
        Station::Spec,
        Station::Design,
        Station::Dev,
        Station::Test,
        Station::Review,
        Station::AwaitingApproval,
        Station::Merge,
        Station::Done,
    ];

    /// The id on the wire and in job ids.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Spec => "spec",
            Self::Design => "design",
            Self::Dev => "dev",
            Self::Test => "test",
            Self::Review => "review",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Merge => "merge",
            Self::Done => "done",
        }
    }

    /// The name the board shows.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Backlog => "Backlog",
            Self::Spec => "Spec",
            Self::Design => "Design",
            Self::Dev => "Dev",
            Self::Test => "Test",
            Self::Review => "Review",
            Self::AwaitingApproval => "Awaiting approval",
            Self::Merge => "Merge",
            Self::Done => "Done",
        }
    }

    /// True when moving from `self` to `to` follows the train (design 5): one step forward along
    /// `backlog → spec → design → dev → test → review → awaiting_approval → merge → done`, or back to `dev` from
    /// `test`, `review`, `awaiting_approval` or `merge` — findings, failed tests, requested changes and merge
    /// conflicts go back to Dev. Moves on the board itself bypass this; the PM's MCP moves are checked against it.
    pub fn allows_flow_to(self, to: Station) -> bool {
        let position = |station: Station| Self::ALL.iter().position(|known| *known == station);

        match (position(self), position(to)) {
            (Some(from), Some(to)) => {
                to == from + 1
                    || (to == position(Station::Dev).unwrap()
                        && from > position(Station::Dev).unwrap()
                        && from <= position(Station::Merge).unwrap())
            }
            _ => false,
        }
    }
}

impl fmt::Display for Station {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Station {
    type Err = UnknownStation;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|station| station.as_str() == text)
            .ok_or_else(|| UnknownStation(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_station_round_trips() {
        for station in Station::ALL {
            assert_eq!(station.as_str().parse::<Station>(), Ok(station));

            let json = serde_json::to_string(&station).unwrap();
            assert_eq!(json, format!("\"{}\"", station.as_str()));
            assert_eq!(serde_json::from_str::<Station>(&json).unwrap(), station);
        }
    }

    #[test]
    fn unknown_id_is_an_error() {
        assert!("nope".parse::<Station>().is_err());
    }

    #[test]
    fn the_flow_allows_one_step_forward_and_back_to_dev_from_test_review_awaiting_approval_and_merge() {
        use Station::*;

        // One step forward along the train.
        for pair in [
            (Backlog, Spec),
            (Spec, Design),
            (Design, Dev),
            (Dev, Test),
            (Test, Review),
            (Review, AwaitingApproval),
            (AwaitingApproval, Merge),
            (Merge, Done),
        ] {
            assert!(pair.0.allows_flow_to(pair.1), "{pair:?}");
        }

        // Back to dev with findings, failed tests, requested changes or a merge conflict.
        for from in [Test, Review, AwaitingApproval, Merge] {
            assert!(from.allows_flow_to(Dev), "{from:?} -> dev");
        }

        // Anything else is not the flow: skipping stations, going backwards, out of done, into the train.
        for (from, to) in [
            (Backlog, Dev),
            (Backlog, Done),
            (Spec, Test),
            (Dev, Backlog),
            (Dev, Review),
            (Test, Spec),
            (Done, Dev),
            (Merge, Backlog),
            (Dev, Dev),
        ] {
            assert!(!from.allows_flow_to(to), "{from:?} -> {to:?}");
        }
    }
}
