//! What `up` records as replaced, kept, cancelled or optional: the oracle table over the
//! replica states, and the tests next to it.

#[cfg(all(test, unix))]
mod up_cascade_partial;
#[cfg(all(test, unix))]
mod up_failed_dependent_kept;
#[cfg(all(test, unix))]
mod up_optional_and_held;
#[cfg(all(test, unix))]
mod up_partial_outcomes;
#[cfg(all(test, unix))]
pub(super) mod up_replacement_recorded;
#[cfg(all(test, unix))]
mod up_tolerated_recorded;
