//! The pre-pass that refuses what the limits do not allow. A text with aliases
//! that is longer than its alias document size ceiling is refused by its size
//! before anything is read. The other ceilings are applied by the loader's own
//! scanner while it reads, so a refused text costs at most what a valid text of
//! the same size costs. After an error, this scan runs to decide which refusal
//! is reported.

use crate::error::{Error, Kind, ALIAS_DOCUMENT_BYTES_EXCEEDED, ALIAS_LIMIT_EXCEEDED};
use crate::limits::Limits;
use crate::reader::Reader;
use crate::scanner::{Scanner, TokenKind};

/// Read the tokens of `reader`, which holds `length` bytes, and refuse what
/// `limits` does not allow. Nothing is parsed. A syntax error ends the reading
/// without a refusal: the load reports it.
pub fn prepass(reader: Reader<'_>, length: usize, limits: &Limits) -> Result<(), Error> {
	if limits.flow_depth.is_none()
		&& limits.aliases.is_none()
		&& limits.alias_document_bytes.is_none()
		&& limits.expanded_nodes.is_none()
		&& limits.expanded_bytes.is_none()
	{
		return Ok(());
	}
	scan(reader, length, limits)
}

/// Whether `input` must be refused by the pre-pass before it is read. The size
/// rule of an alias document is the one refusal that the loader does not
/// make: a text longer than `alias_document_bytes` that holds a `*` is read
/// without error by the loader, so nothing else would report it. A `*` is
/// needed for an alias token, so a text without one is never refused by size.
pub fn must_run_first(input: &str, limits: &Limits) -> bool {
	limits
		.alias_document_bytes
		.is_some_and(|max| input.len() > max && input.contains('*'))
}

/// Read the tokens of `reader`, which holds `length` bytes, and refuse what
/// `limits` does not allow.
fn scan(reader: Reader<'_>, length: usize, limits: &Limits) -> Result<(), Error> {
	let mut scanner = Scanner::with_reader(reader, *limits);
	let mut saw_alias = false;
	let mut refusal = None;
	loop {
		match scanner.next_token() {
			Ok(Some(token)) => {
				saw_alias |= matches!(token.kind, TokenKind::Alias { .. });
			}
			Ok(None) => break,
			Err(error) => {
				if error.kind() == Kind::Limit {
					refusal = Some(error);
				}
				break;
			}
		}
	}
	// A document that uses aliases and is too long is refused by its size first,
	// whichever count it also passed.
	if let Some(max) = limits.alias_document_bytes {
		let counted = refusal
			.as_ref()
			.is_some_and(|error| error.to_string().starts_with(ALIAS_LIMIT_EXCEEDED));
		if length > max && (saw_alias || counted) {
			return Err(Error::limit(ALIAS_DOCUMENT_BYTES_EXCEEDED, None));
		}
	}
	match refusal {
		Some(error) => Err(error),
		None => Ok(()),
	}
}

#[cfg(test)]
#[path = "prepass_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "prepass_limits_tests.rs"]
mod limits_tests;
