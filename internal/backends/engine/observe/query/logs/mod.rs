//! Log streaming: what `logs` prints, and the rules every stream shares.
//!
//! `filters` validates `--tail`/`--since`/`--until`, `prefix` tags each line
//! with `{service} | `, `stream` holds the label, the query string and how a
//! stream is classified when it ends, and `with_display` is the command that
//! drives them. The option structs stay in the parent `options.rs` because
//! `images` shares them.

mod egress_events;
mod filters;
mod follow;
mod prefix;
mod stream;
mod timestamps;
mod with_display;

pub use egress_events::check_egress_events;
pub(in crate::backends::engine) use stream::stream_broke_mid_output;
pub(in crate::backends::engine) use stream::stream_lost_output;
