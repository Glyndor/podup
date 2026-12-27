//! What the engine learns from the daemon about the host it runs on: the log
//! driver it defaults to, and the cgroup layout that decides which limits a
//! container can carry. One `GET /info` answers both, read once per
//! invocation.

pub(in crate::backends::engine) mod info;
mod log_driver;
pub(super) mod published_ports;
mod rootless;
