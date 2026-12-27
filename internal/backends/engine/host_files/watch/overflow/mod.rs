//! Tests of the recovery after a watch overflow and of the refused removals it retries.

#[cfg(all(test, unix))]
mod covered_tests;

#[cfg(all(test, unix))]
mod overflow_refusal_tests;

#[cfg(all(test, unix))]
pub(in crate::backends::engine::host_files::watch) mod overflow_tests;

#[cfg(all(test, unix))]
pub(in crate::backends::engine::host_files::watch) mod scaled_tests;
