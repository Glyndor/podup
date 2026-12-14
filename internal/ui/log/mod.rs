//! podup's own log output: the filter the `RUST_LOG` variable sets, the text
//! of an event's fields, and the subscriber that writes one line per event.

mod fields;
mod filter;
mod subscriber;

pub use fields::fields_text;
pub use filter::LogFilter;
pub use subscriber::{capture, plain_line, LineFormat, LineSubscriber, Sink};
