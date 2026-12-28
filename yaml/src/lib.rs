//! The YAML reader and writer of podup. The workspace names this crate for YAML
//! and nothing else; the library it replaced is a test oracle only.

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
pub mod locate;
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
#[doc(hidden)]
pub mod ser_events;
#[doc(hidden)]
pub mod value;

pub use de::text::{from_slice, from_str, Deserializer};
pub use de::value::from_value;
pub use error::{Error, Wanted};
pub use number::Number;
pub use ser::to_value;
pub use ser_events::to_string;
pub use value::{Mapping, Value};

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
