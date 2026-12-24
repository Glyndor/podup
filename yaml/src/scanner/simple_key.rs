//! The simple keys of the scanner: a mapping key written without `?` is known
//! only when its `:` is read, so the scanner keeps the place where each candidate
//! began. Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

use super::Scanner;
use crate::error::{Error, Mark};
use crate::limits::SIMPLE_KEY_BYTES;

const KEY_CONTEXT: &str = "while scanning a simple key";
const EXPECTED_COLON: &str = "could not find expected ':'";

/// A candidate simple key: where it began and which token it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SimpleKey {
	/// Whether the text may still turn out to be a key.
	pub possible: bool,
	/// Whether it must be one, because a block mapping key is expected here.
	pub required: bool,
	/// The number of the token the key starts at.
	pub token_number: usize,
	/// Where the key starts.
	pub mark: Mark,
}

/// Whether a key that began at `key` is too far behind `now` to be a key: it
/// has left its line, or it is longer than the byte ceiling.
fn is_stale(key: Mark, now: Mark) -> bool {
	key.line < now.line || key.index.saturating_add(SIMPLE_KEY_BYTES) < now.index
}

impl Scanner<'_> {
	/// Record a candidate key at the next token, when one may begin there. The
	/// key is required when it sits at the block indentation, outside flow
	/// collections.
	pub(crate) fn save_simple_key(&mut self) -> Result<(), Error> {
		let mark = self.mark();
		let required = self.flow_level == 0 && self.indent == Some(mark.column);
		if !self.simple_key_allowed {
			return Ok(());
		}
		let key = SimpleKey {
			possible: true,
			required,
			token_number: self.tokens_parsed.saturating_add(self.tokens.len()),
			mark,
		};
		self.remove_simple_key()?;
		let len = self.simple_keys.len();
		if let Some(last) = self.simple_keys.last_mut() {
			*last = key;
		}
		self.not_simple_keys = self.not_simple_keys.min(len.saturating_sub(1));
		Ok(())
	}

	/// Give up the candidate on top of the stack. A required one is an error,
	/// because no `:` came for it.
	pub(crate) fn remove_simple_key(&mut self) -> Result<(), Error> {
		let Some(key) = self.simple_keys.last().copied() else {
			return Ok(());
		};
		if key.possible && key.required {
			return Err(self.scan_error(KEY_CONTEXT, key.mark, EXPECTED_COLON));
		}
		if let Some(last) = self.simple_keys.last_mut() {
			last.possible = false;
		}
		Ok(())
	}

	/// Give up every candidate that has gone stale. The walk starts at
	/// `not_simple_keys` and stops at the first live one: a key of a deeper level
	/// was saved after one of a shallower level, so every later candidate is
	/// live too, and only the first can be the one a `:` belongs to.
	pub(crate) fn stale_simple_keys(&mut self) -> Result<(), Error> {
		let now = self.mark();
		while let Some(key) = self.simple_keys.get(self.not_simple_keys).copied() {
			if key.possible {
				if !is_stale(key.mark, now) {
					break;
				}
				if key.required {
					return Err(self.scan_error(KEY_CONTEXT, key.mark, EXPECTED_COLON));
				}
				if let Some(entry) = self.simple_keys.get_mut(self.not_simple_keys) {
					entry.possible = false;
				}
			}
			self.not_simple_keys = self.not_simple_keys.saturating_add(1);
		}
		Ok(())
	}

	/// Open a candidate for a flow collection.
	pub(crate) fn push_flow_key(&mut self) {
		self.simple_keys.push(SimpleKey::default());
	}

	/// Close the candidates of a flow collection, and keep `not_simple_keys`
	/// within what is left.
	pub(crate) fn pop_flow_key(&mut self) {
		self.simple_keys.pop();
		self.not_simple_keys = self.not_simple_keys.min(self.simple_keys.len());
	}

	/// Whether the candidate at `not_simple_keys` is possible and begins at the
	/// token that is next to be parsed. Possible candidates have increasing token
	/// numbers, so only the first of them can be that token.
	pub(crate) fn key_blocks_head(&self) -> bool {
		self.simple_keys
			.get(self.not_simple_keys)
			.is_some_and(|key| key.possible && key.token_number == self.tokens_parsed)
	}
}

#[cfg(test)]
#[path = "simple_key_tests.rs"]
mod tests;
