//! The PC side of Mic Time, shared by `mic-cli` and the desktop app: the key
//! store, effect settings, the audio receiver, finding phones, and the
//! supervisor that connects, pairs and reconnects. Audio never leaves native
//! code; a UI reads snapshots and calls methods.

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

pub mod discover;
pub mod effects;
pub mod gaps;
pub mod pc;
pub mod receiver;
pub mod store;
