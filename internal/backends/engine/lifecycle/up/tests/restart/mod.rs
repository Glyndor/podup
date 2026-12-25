//! The restart cascade tests of `up`: the cascade through `up`, the outcome of
//! `up_one_service`, the order of the cascade, and the fixtures they share.

mod cascade;
mod egress;
#[cfg(all(test, unix))]
mod hook_fixtures;
mod hooks;
#[cfg(all(test, unix))]
mod post_start_daemon;
mod recorded;
mod restart_fixtures;

/// Serialises the tests that read the log through a capture. Their captures race
/// on tracing's shared callsite interest when they run in parallel, so each one
/// holds this lock for its whole body.
pub(super) static LOG_CAPTURE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
