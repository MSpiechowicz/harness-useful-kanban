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
    SecurityReview,
    AwaitingApproval,
    Merge,
    Done,
    Cancelled,
}

/// At most this many rounds a ticket goes through (design 5): a failing test, review or security review sends it
/// back to dev, and past this many rounds the PM re-plans or escalates. Job keys count rounds from 1 (`r1`, `r2`,
/// …); the stored `tickets.round` counts from 0, so the last allowed stored round is `MAX_ROUNDS - 1`.
pub const MAX_ROUNDS: i64 = 3;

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
    pub const ALL: [Station; 11] = [
        Station::Backlog,
        Station::Spec,
        Station::Design,
        Station::Dev,
        Station::Test,
        Station::Review,
        Station::SecurityReview,
        Station::AwaitingApproval,
        Station::Merge,
        Station::Done,
        Station::Cancelled,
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
            Self::SecurityReview => "security_review",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Merge => "merge",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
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
            Self::SecurityReview => "Security review",
            Self::AwaitingApproval => "Awaiting approval",
            Self::Merge => "Merge",
            Self::Done => "Done",
            Self::Cancelled => "Cancelled",
        }
    }

    /// True when moving from `self` to `to` is the rework bounce of design 5 — back to `dev` with findings, failed
    /// tests, requested changes or a merge conflict, from `test`, `review`, `security_review`, `awaiting_approval`
    /// or `merge` (the same stations [`Station::allows_flow_to`] sends back). A move to `dev` from an earlier
    /// station is forward along the train, not a rework.
    pub fn is_rework(self, to: Station) -> bool {
        if to != Station::Dev {
            return false;
        }

        let position = |station: Station| Self::ALL.iter().position(|known| *known == station);
        let dev = position(Station::Dev).unwrap();
        let merge = position(Station::Merge).unwrap();

        matches!(position(self), Some(from) if from > dev && from <= merge)
    }

    /// True when moving from `self` to `to` follows the train (design 5): forward to any later station — the PM
    /// picks the stations per ticket, so `design` or `security_review` may be skipped when the task does not need
    /// them — back to `dev` from `test`, `review`, `security_review`, `awaiting_approval` or `merge` (findings,
    /// failed tests, requested changes and merge conflicts go back to Dev), or to `cancelled` from any station
    /// (an agent found the ticket already implemented or no longer relevant). `done` and `cancelled` are terminal.
    /// Moves on the board itself bypass this; the PM's MCP moves are checked against it.
    pub fn allows_flow_to(self, to: Station) -> bool {
        if self == Station::Cancelled || to == Station::Cancelled {
            return to == Station::Cancelled && self != Station::Cancelled;
        }

        let position = |station: Station| Self::ALL.iter().position(|known| *known == station);

        match (position(self), position(to)) {
            (Some(from), Some(to)) => {
                to > from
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
    fn the_flow_allows_forward_picks_back_to_dev_and_to_cancelled_from_anywhere() {
        use Station::*;

        // Forward to any later station: the PM picks the stations per ticket, so design or security_review may
        // be skipped when the task does not need them.
        for (from, to) in [
            (Backlog, Spec),
            (Backlog, Dev),
            (Spec, Test),
            (Review, AwaitingApproval), // security_review skipped
            (Review, SecurityReview),
            (SecurityReview, AwaitingApproval),
            (AwaitingApproval, Merge),
            (Merge, Done),
        ] {
            assert!(from.allows_flow_to(to), "{from:?} -> {to:?}");
        }

        // Back to dev with findings, failed tests, requested changes or a merge conflict.
        for from in [Test, Review, SecurityReview, AwaitingApproval, Merge] {
            assert!(from.allows_flow_to(Dev), "{from:?} -> dev");
        }

        // To cancelled from any station (an agent found the ticket done already or no longer relevant).
        for from in Station::ALL {
            if from != Cancelled {
                assert!(from.allows_flow_to(Cancelled), "{from:?} -> cancelled");
            }
        }

        // Terminal stations go nowhere, and backwards moves that are not back-to-dev are not the flow.
        for (from, to) in [
            (Cancelled, Backlog),
            (Cancelled, Done),
            (Done, Dev),
            (Dev, Backlog),
            (Test, Spec),
            (Merge, Review),
            (Dev, Dev),
        ] {
            assert!(!from.allows_flow_to(to), "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn only_the_stations_after_dev_up_to_merge_rework_back_to_dev() {
        use Station::*;

        // The rework bounce: findings, failed tests, requested changes and merge conflicts go back to dev.
        for from in [Test, Review, SecurityReview, AwaitingApproval, Merge] {
            assert!(from.is_rework(Dev), "{from:?} -> dev");
        }

        // Forward moves to dev are not a rework, and neither is anywhere else.
        for (from, to) in [
            (Backlog, Dev),
            (Spec, Dev),
            (Design, Dev),
            (Dev, Dev),
            (Done, Dev),
            (Cancelled, Dev),
            (Test, Spec),
            (Test, Cancelled),
            (Merge, Done),
        ] {
            assert!(!from.is_rework(to), "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn the_round_cap_is_three_rounds_counting_the_first_as_r1() {
        // Job keys count from 1, so the stored round 0 is r1 and the cap leaves the stored round at MAX_ROUNDS - 1.
        assert_eq!(MAX_ROUNDS, 3);
    }
}
