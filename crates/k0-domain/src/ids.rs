//! Stable identifiers for K0 entities.
//!
//! All identifiers are UUID backed so they can be exchanged across processes and
//! persisted without collisions. They serialize as transparent strings.

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! id_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Generate a new random identifier.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// Wrap an existing UUID.
            #[must_use]
            pub const fn from_uuid(id: Uuid) -> Self {
                Self(id)
            }

            /// Borrow the underlying UUID.
            #[must_use]
            pub const fn as_uuid(&self) -> &Uuid {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ok(Self(Uuid::parse_str(s)?))
            }
        }
    };
}

id_type!(WorkspaceId, "Identifies an opened workspace root.");
id_type!(DocumentId, "Identifies a canonical in-memory document.");
id_type!(ParticipantId, "Identifies a participant in a collaboration session.");
id_type!(SessionId, "Identifies a collaboration session.");
id_type!(MessageId, "Identifies a single protocol message for replay detection.");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_roundtrip_through_text() {
        let a = DocumentId::new();
        let b = DocumentId::new();
        assert_ne!(a, b);

        let parsed: DocumentId = a.to_string().parse().unwrap();
        assert_eq!(a, parsed);
    }

    #[test]
    fn distinct_id_types_do_not_mix() {
        let workspace = WorkspaceId::new();
        let participant = ParticipantId::from_uuid(*workspace.as_uuid());
        assert_eq!(workspace.as_uuid(), participant.as_uuid());
    }
}
