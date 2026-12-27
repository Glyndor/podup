//! The domain of the old reader, the constructs on which the two readers may
//! differ, and the verdict of one comparison. The file is plain text: the fuzz
//! target of the differential comparison includes it by path, so it names no
//! crate item.

use std::collections::HashSet;

/// Flow nesting above which the old reader is not run: it is quadratic in depth.
pub const FLOW_DEPTH: usize = 100;

/// Inputs longer than this are not run against the old reader.
pub const SIZE: usize = 64 * 1024;

/// Whether the old reader is run on `text`: at most `SIZE` bytes, and at most
/// `FLOW_DEPTH` opening brackets. Every opening bracket counts, whether it is
/// quoted, in a comment or closed, so the count is never below the nesting the
/// parser sees. A closing bracket never lowers it.
pub fn in_domain(text: &str) -> bool {
	let openers = text
		.bytes()
		.filter(|byte| matches!(byte, b'[' | b'{'))
		.count();
	text.len() <= SIZE && openers <= FLOW_DEPTH
}

/// Whether `text` holds a construct on which the two readers may differ: an
/// anchor name written twice (D1), a byte order mark (D4), a character the reader
/// refuses (D3), or a `0b`, `0x` or `0o` spelling in either case (D5). The test is
/// textual and errs towards a trigger.
pub fn has_trigger(text: &str) -> bool {
	repeated_anchor(text)
		|| text.chars().any(refused_or_byte_order_mark)
		|| text.as_bytes().windows(2).any(|pair| {
			pair[0] == b'0' && matches!(pair[1].to_ascii_lowercase(), b'b' | b'x' | b'o')
		})
}

/// Whether one anchor name is written twice. A name ends at white space or at a
/// flow indicator; the text after an `&` in quotes counts as a name too, which
/// errs towards a trigger.
fn repeated_anchor(text: &str) -> bool {
	let mut names = HashSet::new();
	text.split('&')
		.skip(1)
		.map(anchor_name)
		.any(|name| !name.is_empty() && !names.insert(name))
}

fn anchor_name(rest: &str) -> &str {
	let end = rest
		.find(|c: char| c.is_whitespace() || matches!(c, ',' | '[' | ']' | '{' | '}'))
		.unwrap_or(rest.len());
	&rest[..end]
}

fn refused_or_byte_order_mark(c: char) -> bool {
	(c < ' ' && !matches!(c, '\t' | '\n' | '\r'))
		|| ('\u{7f}'..='\u{9f}').contains(&c)
		|| matches!(c, '\u{fffe}' | '\u{ffff}' | '\u{feff}')
}

/// What one comparison says of one input.
#[derive(Debug, PartialEq, Eq)]
pub enum Judgement {
	/// Outside the domain, or with a trigger: not compared, and never agreement.
	LeftOut,
	/// The two outcomes are the same.
	Agree,
	/// The two outcomes differ on an input with no trigger; the text says both.
	Differ(String),
}

/// Judges one input from its two outcomes, each rendered as text in one format.
pub fn judge(input: &str, ours: &str, theirs: &str) -> Judgement {
	if !in_domain(input) || has_trigger(input) {
		Judgement::LeftOut
	} else if ours == theirs {
		Judgement::Agree
	} else {
		Judgement::Differ(format!("{input:?}: reader {ours}, library {theirs}"))
	}
}
