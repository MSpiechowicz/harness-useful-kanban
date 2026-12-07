//! The roles of the squad. A job names the role that works it, and a role works the station it is bound to (the dev
//! station has two: backend and frontend, and the PM picks one when it dispatches). The PM works no station: its
//! turns are MCP tool calls on the board.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::station::Station;

/// A role of the squad, in flow order. The spec station has two roles — scout (research) and planner (the plan) —
/// and dev has backend and frontend; the PM picks one when it dispatches. The PM works no station: its turns are
/// MCP tool calls on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Pm,
    Scout,
    Planner,
    Designer,
    Backend,
    Frontend,
    Tester,
    Reviewer,
    SecurityReviewer,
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
    pub const ALL: [Role; 9] = [
        Role::Pm,
        Role::Scout,
        Role::Planner,
        Role::Designer,
        Role::Backend,
        Role::Frontend,
        Role::Tester,
        Role::Reviewer,
        Role::SecurityReviewer,
    ];

    /// The id on the wire, in the config file and in seat ids.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pm => "pm",
            Self::Scout => "scout",
            Self::Planner => "planner",
            Self::Designer => "designer",
            Self::Backend => "backend",
            Self::Frontend => "frontend",
            Self::Tester => "tester",
            Self::Reviewer => "reviewer",
            Self::SecurityReviewer => "security_reviewer",
        }
    }

    /// The station this role works; none for the PM, which works the board over MCP, not a station. The spec station
    /// is research (scout) and planning (planner) — design is UX and belongs to the designer.
    pub const fn station(self) -> Option<Station> {
        match self {
            Self::Pm => None,
            Self::Scout | Self::Planner => Some(Station::Spec),
            Self::Designer => Some(Station::Design),
            Self::Backend | Self::Frontend => Some(Station::Dev),
            Self::Tester => Some(Station::Test),
            Self::Reviewer => Some(Station::Review),
            Self::SecurityReviewer => Some(Station::SecurityReview),
        }
    }

    /// True for the roles that change the repository (backend, frontend and tester); the others only read.
    pub const fn writes(self) -> bool {
        matches!(self, Self::Backend | Self::Frontend | Self::Tester)
    }

    /// True when this role works `station`: the station's own roles (spec has scout and planner, dev has backend
    /// and frontend).
    pub fn serves(self, station: Station) -> bool {
        self.station() == Some(station)
    }

    /// The role that works `station` by default (planner for spec, backend for dev; the PM may dispatch the scout or
    /// the frontend explicitly); none for a station nobody works (the backlog, the approval, the merge, done,
    /// cancelled).
    pub const fn for_station(station: Station) -> Option<Self> {
        match station {
            Station::Spec => Some(Self::Planner),
            Station::Design => Some(Self::Designer),
            Station::Dev => Some(Self::Backend),
            Station::Test => Some(Self::Tester),
            Station::Review => Some(Self::Reviewer),
            Station::SecurityReview => Some(Self::SecurityReviewer),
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
    fn every_role_round_trips() {
        for role in Role::ALL {
            assert_eq!(role.as_str().parse::<Role>(), Ok(role));

            let json = serde_json::to_string(&role).unwrap();
            assert_eq!(json, format!("\"{}\"", role.as_str()));
            assert_eq!(serde_json::from_str::<Role>(&json).unwrap(), role);
        }

        assert!("chef".parse::<Role>().is_err());
    }

    #[test]
    fn the_stations_map_to_their_roles() {
        assert_eq!(Role::for_station(Station::Spec), Some(Role::Planner));
        assert_eq!(Role::for_station(Station::Design), Some(Role::Designer));
        assert_eq!(Role::for_station(Station::Dev), Some(Role::Backend));
        assert_eq!(Role::for_station(Station::Test), Some(Role::Tester));
        assert_eq!(Role::for_station(Station::Review), Some(Role::Reviewer));
        assert_eq!(Role::for_station(Station::SecurityReview), Some(Role::SecurityReviewer));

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
    fn scout_and_planner_serve_spec_backend_and_frontend_serve_dev_and_the_pm_serves_nothing() {
        assert!(Role::Scout.serves(Station::Spec));
        assert!(Role::Planner.serves(Station::Spec));
        assert!(Role::Designer.serves(Station::Design));
        assert!(Role::Backend.serves(Station::Dev));
        assert!(Role::Frontend.serves(Station::Dev));
        assert!(!Role::Backend.serves(Station::Test));
        assert!(!Role::Designer.serves(Station::Spec));
        assert!(!Role::Pm.serves(Station::Spec));
        assert_eq!(Role::Pm.station(), None);
    }

    #[test]
    fn only_backend_frontend_and_tester_write() {
        for role in Role::ALL {
            assert_eq!(
                role.writes(),
                matches!(role, Role::Backend | Role::Frontend | Role::Tester)
            );
        }
    }
}
