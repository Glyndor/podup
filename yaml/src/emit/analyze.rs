//! Writing YAML: the block layout and the scalar styles of libyaml's emitter.
//!
//! Adapted from libyaml-rs (`src/emitter.rs`); see `yaml/LICENSE-libyaml`.

use crate::reader::is_break;

/// A scalar style, as the caller asks for it or as it is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
	Any,
	Plain,
	SingleQuoted,
	Literal,
	DoubleQuoted,
}

/// What the text of a scalar allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Analysis {
	/// The text contains a line break.
	pub multiline: bool,
	/// The text may be written without quotes.
	pub plain_allowed: bool,
	/// The text may be written in single quotes.
	pub single_quoted_allowed: bool,
	/// The text may be written as a block literal.
	pub block_allowed: bool,
}

/// Flags gathered while scanning the text, named after libyaml's analysis.
#[derive(Default)]
struct Flags {
	indicator: bool,
	line_breaks: bool,
	special: bool,
	leading_space: bool,
	leading_break: bool,
	trailing_space: bool,
	trailing_break: bool,
	break_space: bool,
	space_break: bool,
	previous_space: bool,
	previous_break: bool,
	preceded_by_whitespace: bool,
}

/// Whether libyaml writes `c` as it is. Other characters are escaped inside
/// double quotes, which is why a text holding one of them allows nothing else.
pub fn is_writable(c: char) -> bool {
	c != '\u{feff}'
		&& matches!(
			c,
			'\n' | ' '..='~'
				| '\u{a0}'..='\u{d7ff}'
				| '\u{e000}'..='\u{fffd}'
				| '\u{10000}'..='\u{10ffff}'
		)
}

/// Whether the character after a position ends a word: a space, a tab, a NUL,
/// a line break, or the end of the text.
fn blankz(next: Option<char>) -> bool {
	match next {
		None => true,
		Some(c) => matches!(c, ' ' | '\t' | '\0') || is_break(c),
	}
}

/// Which written styles the text of a scalar allows, in block context.
pub fn analyze(value: &str) -> Analysis {
	if value.is_empty() {
		return Analysis {
			multiline: false,
			plain_allowed: true,
			single_quoted_allowed: true,
			block_allowed: false,
		};
	}
	let mut flags = Flags {
		preceded_by_whitespace: true,
		..Flags::default()
	};
	if value.starts_with("---") || value.starts_with("...") {
		flags.indicator = true;
	}
	let mut chars = value.chars().peekable();
	let mut first = true;
	while let Some(c) = chars.next() {
		let last = chars.peek().is_none();
		let followed = blankz(chars.peek().copied());
		if first {
			let always = matches!(
				c,
				'#' | ','
					| '['
					| ']'
					| '{'
					| '}'
					| '&'
					| '*'
					| '!'
					| '|'
					| '>'
					| '\''
					| '"'
					| '%'
					| '@'
					| '`'
			);
			if always || (matches!(c, '?' | ':' | '-') && followed) {
				flags.indicator = true;
			}
		} else if (c == ':' && followed) || (c == '#' && flags.preceded_by_whitespace) {
			flags.indicator = true;
		}
		if !is_writable(c) {
			flags.special = true;
		}
		if is_break(c) {
			flags.line_breaks = true;
		}
		// Only the space counts here; a tab is an ordinary character for spacing.
		if c == ' ' {
			if first {
				flags.leading_space = true;
			}
			if last {
				flags.trailing_space = true;
			}
			if flags.previous_break {
				flags.break_space = true;
			}
			flags.previous_space = true;
			flags.previous_break = false;
		} else if is_break(c) {
			if first {
				flags.leading_break = true;
			}
			if last {
				flags.trailing_break = true;
			}
			if flags.previous_space {
				flags.space_break = true;
			}
			flags.previous_space = false;
			flags.previous_break = true;
		} else {
			flags.previous_space = false;
			flags.previous_break = false;
		}
		flags.preceded_by_whitespace = blankz(Some(c));
		first = false;
	}
	let mut analysis = Analysis {
		multiline: flags.line_breaks,
		plain_allowed: true,
		single_quoted_allowed: true,
		block_allowed: true,
	};
	if flags.leading_space || flags.leading_break || flags.trailing_space || flags.trailing_break {
		analysis.plain_allowed = false;
	}
	if flags.trailing_space {
		analysis.block_allowed = false;
	}
	if flags.break_space {
		analysis.plain_allowed = false;
		analysis.single_quoted_allowed = false;
	}
	if flags.space_break || flags.special {
		analysis.plain_allowed = false;
		analysis.single_quoted_allowed = false;
		analysis.block_allowed = false;
	}
	if flags.line_breaks {
		analysis.plain_allowed = false;
	}
	if flags.indicator {
		analysis.plain_allowed = false;
	}
	analysis
}

/// The style a scalar is written in, given the style asked for and what its
/// text allows. `simple_key` is set when the scalar is a mapping key.
pub fn select_style(requested: Style, analysis: Analysis, empty: bool, simple_key: bool) -> Style {
	let mut style = if requested == Style::Any {
		Style::Plain
	} else {
		requested
	};
	if simple_key && analysis.multiline {
		style = Style::DoubleQuoted;
	}
	if style == Style::Plain {
		if !analysis.plain_allowed {
			style = Style::SingleQuoted;
		}
		if empty && simple_key {
			style = Style::SingleQuoted;
		}
	}
	if style == Style::SingleQuoted && !analysis.single_quoted_allowed {
		style = Style::DoubleQuoted;
	}
	if style == Style::Literal && (!analysis.block_allowed || simple_key) {
		style = Style::DoubleQuoted;
	}
	style
}

#[cfg(test)]
#[path = "analyze_tests.rs"]
mod tests;
