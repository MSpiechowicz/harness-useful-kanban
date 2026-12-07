//! The roles of the squad. A job names the role that works it, and a role works the station it is bound to.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::station::Station;

/// A role of the squad, in flow order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Pm,
    Designer,
    Developer,
    Tester,
    Reviewer,
}

/// The text is not the wire id of any role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownRole(pub String);

impl fmt::Display for UnknownRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown role `{}`", self.0)
    }
}

impl std::error::Error for UnknownRole {}

impl Role {
    /// Every role in flow order.
    pub const ALL: [Role; 5] = [Role::Pm, Role::Designer, Role::Developer, Role::Tester, Role::Reviewer];

    /// The id on the wire, in the config file and in seat ids.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pm => "pm",
            Self::Designer => "designer",
            Self::Developer => "developer",
            Self::Tester => "tester",
            Self::Reviewer => "reviewer",
        }
    }

    /// The station this role works.
    pub const fn station(self) -> Station {
        match self {
            Self::Pm => Station::Spec,
            Self::Designer => Station::Design,
            Self::Developer => Station::Dev,
            Self::Tester => Station::Test,
            Self::Reviewer => Station::Review,
        }
    }

    /// True for the roles that change the repository (the developer and the tester); the others only read.
    pub const fn writes(self) -> bool {
        matches!(self, Self::Developer | Self::Tester)
    }

    /// The role that works `station`; none for a station nobody works (the backlog, the approval, the merge, done,
    /// cancelled). The security review is the reviewer's second pass.
    pub const fn for_station(station: Station) -> Option<Self> {
        match station {
            Station::Spec => Some(Self::Pm),
            Station::Design => Some(Self::Designer),
            Station::Dev => Some(Self::Developer),
            Station::Test => Some(Self::Tester),
            Station::Review | Station::SecurityReview => Some(Self::Reviewer),
            Station::Backlog | Station::AwaitingApproval | Station::Merge | Station::Done | Station::Cancelled => None,
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = UnknownRole;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|role| role.as_str() == text)
            .ok_or_else(|| UnknownRole(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_round_trips_and_works_its_own_station() {
        for role in Role::ALL {
            assert_eq!(role.as_str().parse::<Role>(), Ok(role));
            assert_eq!(Role::for_station(role.station()), Some(role));

            let json = serde_json::to_string(&role).unwrap();
            assert_eq!(json, format!("\"{}\"", role.as_str()));
            assert_eq!(serde_json::from_str::<Role>(&json).unwrap(), role);
        }
    }

    #[test]
    fn only_the_developer_and_the_tester_write() {
        for role in Role::ALL {
            assert_eq!(role.writes(), matches!(role, Role::Developer | Role::Tester));
        }
    }

    #[test]
    fn the_stations_nobody_works_have_no_role() {
        for station in [
            Station::Backlog,
            Station::AwaitingApproval,
            Station::Merge,
            Station::Done,
            Station::Cancelled,
        ] {
            assert_eq!(Role::for_station(station), None);
        }
    }

    #[test]
    fn the_security_review_is_the_reviewers_second_pass() {
        assert_eq!(Role::for_station(Station::SecurityReview), Some(Role::Reviewer));
    }

    #[test]
    fn unknown_id_is_an_error() {
        assert!("manager".parse::<Role>().is_err());
    }
}
