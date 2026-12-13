//! The id of a job as people and commit trailers write it: `#12/dev/r1`.

use std::fmt;
use std::str::FromStr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::station::Station;

/// Names a job by its ticket, station, round and attempt.
///
/// `round` is the ticket's stored round, counted from 0; the text counts rounds from 1, so round 0 reads `r1`. The
/// first attempt at a station and round has no suffix and a retry after a failed or cancelled job adds one: `#12/dev/r1`,
/// then `#12/dev/r1.2`, `#12/dev/r1.3`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JobKey {
    pub ticket: i64,
    pub station: Station,
    pub round: i64,
    /// PM turns have their own attempt sequence even when they share the station.
    pub pm: bool,
    pub attempt: i64,
}

/// The text is not a job key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidJobKey(pub String);

impl fmt::Display for InvalidJobKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` is not a job key such as #12/dev/r1 or #12/dev/r1.2", self.0)
    }
}

impl std::error::Error for InvalidJobKey {}

impl fmt::Display for JobKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = if self.pm { "pm-" } else { "" };
        write!(f, "#{}/{prefix}{}/r{}", self.ticket, self.station, self.round + 1)?;

        if self.attempt > 1 {
            write!(f, ".{}", self.attempt)?;
        }

        Ok(())
    }
}

impl FromStr for JobKey {
    type Err = InvalidJobKey;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidJobKey(text.to_owned());

        let rest = text.strip_prefix('#').ok_or_else(invalid)?;
        let mut parts = rest.split('/');
        let (Some(ticket), Some(station), Some(round), None) = (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid());
        };

        let ticket = number(ticket).ok_or_else(invalid)?;
        let pm = station.starts_with("pm-");
        let station = station
            .strip_prefix("pm-")
            .unwrap_or(station)
            .parse::<Station>()
            .map_err(|_| invalid())?;

        let round = round.strip_prefix('r').ok_or_else(invalid)?;
        let (round, attempt) = match round.split_once('.') {
            Some((round, attempt)) => (
                round,
                number(attempt).filter(|attempt| *attempt >= 2).ok_or_else(invalid)?,
            ),
            None => (round, 1),
        };
        let round = number(round).filter(|round| *round >= 1).ok_or_else(invalid)? - 1;

        Ok(Self {
            ticket,
            station,
            round,
            pm,
            attempt,
        })
    }
}

/// A plain decimal number: digits only, so no sign, no spaces.
fn number(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    text.parse().ok()
}

impl Serialize for JobKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for JobKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;

        text.parse().map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pm_attempts_round_trip_without_claiming_station_keys() {
        for text in ["#12/pm-backlog/r1", "#12/pm-dev/r2.3"] {
            let key = text.parse::<JobKey>().unwrap();
            assert!(key.pm);
            assert_eq!(key.to_string(), text);
            assert_ne!(key, text.replace("pm-", "").parse().unwrap());
        }
    }

    fn key(ticket: i64, station: Station, round: i64, attempt: i64) -> JobKey {
        JobKey {
            ticket,
            station,
            round,
            pm: false,
            attempt,
        }
    }

    #[test]
    fn rounds_read_from_one_and_the_first_attempt_has_no_suffix() {
        assert_eq!(key(12, Station::Dev, 0, 1).to_string(), "#12/dev/r1");
        assert_eq!(key(12, Station::Dev, 0, 2).to_string(), "#12/dev/r1.2");
        assert_eq!(key(3, Station::Review, 4, 11).to_string(), "#3/review/r5.11");
    }

    #[test]
    fn a_key_round_trips_through_text_and_json() {
        for key in [
            key(12, Station::Dev, 0, 1),
            key(12, Station::Dev, 0, 2),
            key(7, Station::Spec, 9, 3),
        ] {
            assert_eq!(key.to_string().parse::<JobKey>(), Ok(key));

            let json = serde_json::to_string(&key).unwrap();
            assert_eq!(json, format!("\"{key}\""));
            assert_eq!(serde_json::from_str::<JobKey>(&json).unwrap(), key);
        }
    }

    #[test]
    fn text_that_is_not_a_key_is_refused() {
        for text in [
            "",
            "12/dev/r1",
            "#12/dev",
            "#12/dev/r1/x",
            "#12/dev/r0",
            "#12/dev/1",
            "#12/dev/r1.1",
            "#12/dev/r1.0",
            "#12/dev/r1.",
            "#12/dev/r+1",
            "#-1/dev/r1",
            "#12/backlogs/r1",
            "# 12/dev/r1",
            "#12/dev/r99999999999999999999",
        ] {
            assert!(text.parse::<JobKey>().is_err(), "{text}");
        }
    }
}
