//! Deciding whether a file system event matters to a watch rule: the event filter, the ignore and include rules, and write-back detection.

pub(in crate::backends::engine::host_files::watch) mod events;
pub(in crate::backends::engine::host_files::watch) mod ignore_filter;
pub(in crate::backends::engine::host_files::watch) mod removals;
pub(in crate::backends::engine::host_files::watch) mod replicas;
pub(in crate::backends::engine::host_files::watch) mod uploads;
pub(in crate::backends::engine::host_files::watch) mod writeback;

#[cfg(all(test, unix))]
#[path = "recovery_tests.rs"]
mod recovery_tests;
