//! The JSON form of a record. The text fields carry the value the proxy wrote,
//! so a program reads the same value back. The characters a terminal would act
//! on are written as `\uXXXX` escapes instead of raw, so the line is harmless
//! on a screen and still parses to the same value. The escaping is the one
//! `podup::ui::escape_json` applies to every rendered JSON document.

use super::Record;
use crate::error::{ComposeError, Result};
use crate::ui::escape_json;

/// The record as one line of JSON, without a line feed.
pub(super) fn line(record: &Record) -> Result<String> {
	let text = serde_json::to_string(record)
		.map_err(|e| ComposeError::Build(format!("invalid egress record: {e}")))?;
	Ok(escape_json(&text).into_owned())
}
