//! The restart cascade tests of `up`: the cascade through `up`, the outcome of
//! `up_one_service`, the order of the cascade, and the fixtures they share.

#[cfg(unix)]
mod egress_no_deps;
#[cfg(unix)]
mod egress_no_deps_more;
mod egress_owner;
#[cfg(all(test, unix))]
mod hook_fixtures;
#[cfg(all(test, unix))]
mod hook_transport;
#[cfg(all(test, unix))]
mod post_start_daemon;
#[cfg(all(test, unix))]
mod post_start_deadlines;
#[cfg(all(test, unix))]
mod pre_stop_shared;
mod restart_fixtures;
#[cfg(all(test, unix))]
mod up_cascade_cases;
#[cfg(all(test, unix))]
mod up_cascade_failures;
#[cfg(all(test, unix))]
mod up_failed_start_cascade;
#[cfg(all(test, unix))]
mod up_partial_outcomes;
mod up_restart_dependents;
mod up_restart_order;
mod up_restart_outcomes;

/// Serialises the tests that read the log through a capture. Their captures race
/// on tracing's shared callsite interest when they run in parallel, so each one
/// holds this lock for its whole body.
pub(super) static LOG_CAPTURE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[cfg(all(test, unix))]
mod replicas;
#[cfg(all(test, unix))]
mod up_cascade_partial;
#[cfg(all(test, unix))]
mod up_failed_dependent_kept;
#[cfg(all(test, unix))]
mod up_failed_start_pins;
#[cfg(all(test, unix))]
mod up_optional_and_held;
#[cfg(all(test, unix))]
mod up_replacement_recorded;
#[cfg(all(test, unix))]
mod up_tolerated_recorded;
