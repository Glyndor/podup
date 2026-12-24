//! The cascade cases: the plan and the restarts after a replacement, across levels,
//! through profiles, failures and replicas.

#[cfg(all(test, unix))]
mod replicas;
#[cfg(all(test, unix))]
mod up_cascade_cases;
#[cfg(all(test, unix))]
mod up_cascade_failures;
#[cfg(all(test, unix))]
mod up_failed_start_cascade;
#[cfg(all(test, unix))]
pub(super) mod up_failed_start_pins;
mod up_restart_dependents;
mod up_restart_order;
mod up_restart_outcomes;
