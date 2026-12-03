//! The running keep-awake service shared by the menu bar app and the
//! headless CLI holder: the session, the one assertion that backs it, a
//! deadline thread, and the local socket server.

#![cfg(target_os = "macos")]

mod engine;
pub mod ipc;
pub mod store;

pub use engine::{Engine, walltime_at, walltime_in};
