//! Reading an archive that came OUT of a container: tar extraction, the
//! host-side destination guard it asks first, and the streaming bridge that
//! feeds it from a response body.
//!
//! The writing half, what builds the archive that goes IN, lives in
//! [`super::pack`].

pub(crate) mod archive;
pub(in crate::backends::engine::host_files::copy) mod destination;
pub(in crate::backends::engine::host_files::copy) mod stream;
#[cfg(unix)]
mod unix;
#[cfg(any(test, not(unix)))]
mod windows_names;

#[cfg(test)]
mod destination_tests;

#[cfg(all(test, unix))]
mod hostile_support;

#[cfg(all(test, unix))]
mod hostile_tests;

#[cfg(all(test, unix))]
mod hostile_header_tests;

#[cfg(test)]
mod destination_trusted_tests;

#[cfg(all(test, unix))]
mod race_tests;

// Windows spellings of the hostile entries, on every platform.
#[cfg(test)]
mod hostile_windows_tests;
