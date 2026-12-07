use std::fmt;
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

/// The version of the daemon-runner protocol. A different major is incompatible; a minor only adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolVersion {
    pub major: u32,
    pub minor: u32,
}

/// The version this build speaks.
pub const PROTOCOL_VERSION: ProtocolVersion = ProtocolVersion { major: 1, minor: 0 };

/// The majors this build accepts from the other side.
pub const ACCEPTED_MAJORS: RangeInclusive<u32> = 1..=1;

impl fmt::Display for ProtocolVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}
