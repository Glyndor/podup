//! The text a proxy wrote on its standard error, kept as its last few lines.
//!
//! A character that a chunk ends inside of is held back until the next chunk
//! completes it, so a character the daemon split between two frames is decoded
//! whole. Whatever is still held back when the log ends is decoded as it is,
//! and an invalid byte becomes a replacement character.

use std::collections::VecDeque;

use super::super::super::super::utf8::incomplete_tail_len;
use super::bounded;

/// How many of the lines a proxy wrote on its standard error are kept: the last.
const ERROR_LINES: usize = 5;

/// The last lines a proxy wrote on its standard error, each kept as a record
/// field is kept.
#[derive(Debug, Default)]
pub(super) struct ProxyErrors {
	lines: VecDeque<String>,
	/// The unfinished character at the end of the last chunk: at most three bytes.
	pending: Vec<u8>,
}

impl ProxyErrors {
	/// Keeps the lines of one chunk. A line the daemon split between two chunks
	/// is kept as two lines.
	pub(super) fn push(&mut self, chunk: &[u8]) {
		let mut bytes = std::mem::take(&mut self.pending);
		bytes.extend_from_slice(chunk);
		let whole = bytes.len() - incomplete_tail_len(&bytes);
		self.pending = bytes.split_off(whole);
		self.keep(&bytes);
	}

	/// The lines kept, oldest first. A character still held back is decoded now.
	pub(super) fn into_lines(mut self) -> Vec<String> {
		let rest = std::mem::take(&mut self.pending);
		self.keep(&rest);
		Vec::from(self.lines)
	}

	fn keep(&mut self, bytes: &[u8]) {
		for piece in String::from_utf8_lossy(bytes).split('\n') {
			let text = piece.trim_end_matches('\r');
			if text.trim().is_empty() {
				continue;
			}
			if self.lines.len() == ERROR_LINES {
				self.lines.pop_front();
			}
			self.lines.push_back(bounded(text));
		}
	}
}
