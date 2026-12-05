//! Platform-independent logic for Marathon: what a keep-awake session is,
//! when it ends, how durations are written, and the IPC protocol.
//!
//! Nothing here touches macOS, so it all tests on any platform.

pub mod ai;
pub mod command;
mod duration;
mod keeper;
pub mod protocol;
pub mod rules;
pub mod update;

pub use duration::{ParseError, Until, format_clock, format_remaining, format_time};
pub use jiff::{Timestamp, tz::TimeZone};
pub use keeper::{Keeper, Mode, RuleHold, Session, Snapshot};
