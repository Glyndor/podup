//! The YAML reader and writer of podup. It re-exports `yaml_serde`, so that the
//! workspace names one crate of its own for YAML.

#![forbid(unsafe_code)]
#![cfg_attr(
	not(test),
	deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic)
)]

#[doc(hidden)]
pub mod de;
#[cfg(test)]
mod differential;
#[doc(hidden)]
pub mod document;
#[doc(hidden)]
pub mod emit;
#[doc(hidden)]
pub mod error;
#[cfg(test)]
mod legacy;
#[doc(hidden)]
pub mod limits;
#[doc(hidden)]
pub mod number;
#[doc(hidden)]
pub mod parser;
mod policy;
#[doc(hidden)]
pub mod reader;
#[doc(hidden)]
pub mod resolve;
#[doc(hidden)]
pub mod scanner;
#[doc(hidden)]
pub mod ser;
pub mod ser_events;
#[doc(hidden)]
pub mod value;

pub use yaml_serde::*;
