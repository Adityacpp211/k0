//! K0 versioned network message schemas.
//!
//! Control messages are JSON encoded inside a validated [`Envelope`]. CRDT
//! payloads travel as opaque byte vectors and are version-checked at this layer
//! but interpreted by `k0-collab`.

pub mod envelope;
pub mod error;
pub mod message;

pub use envelope::{now_millis, Envelope, MessageBody};
pub use error::ProtocolError;
pub use message::*;
