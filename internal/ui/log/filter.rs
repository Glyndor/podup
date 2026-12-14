use std::str::FromStr;

use tracing::level_filters::LevelFilter;
use tracing::Level;

/// The directives that decide which log events are shown. Built from the
/// value of the `RUST_LOG` variable, or from the command's default when the
/// variable is unset or does not parse.
#[derive(Debug, Clone)]
pub struct LogFilter {
	/// The kept directives, most specific first.
	directives: Vec<Directive>,
}

/// One kept directive: an optional target prefix, an optional field name and
/// the most verbose level it allows.
#[derive(Debug, Clone)]
struct Directive {
	target: Option<String>,
	field: Option<String>,
	level: LevelFilter,
}

/// What one comma-separated piece of a value contributes.
enum Piece {
	/// A valid piece that adds no directive: it names a span or sets a field
	/// to a value.
	Inert,
	/// A valid piece that adds a directive.
	Kept(Directive),
}

/// Where the scanner of one piece is.
#[derive(Clone, Copy)]
enum State {
	/// Nothing read yet.
	Start,
	/// Reading a target or a level word that began at this byte offset.
	Word(usize),
	/// Reading a span name that began at this byte offset.
	Span(usize),
	/// Reading a field name that began at this byte offset.
	Field(usize),
	/// After a span's field, waiting for the closing bracket.
	Fields,
	/// After a span, waiting for the `=` that starts the level.
	Target,
	/// Reading the level that began at this byte offset.
	Level(usize),
}

impl LogFilter {
	/// The filter for a run. `value` is what `RUST_LOG` holds, `None` when it is
	/// unset or not UTF-8. `floor` is the default of the command, used when
	/// `value` is `None` or does not parse.
	pub fn from_env_value(value: Option<&str>, floor: &str) -> Self {
		value
			.and_then(Self::parse)
			.or_else(|| Self::parse(floor))
			.unwrap_or_else(|| Self {
				directives: vec![Directive {
					target: None,
					field: None,
					level: LevelFilter::WARN,
				}],
			})
	}

	/// Parse a whole value. Returns `None` when any piece of it is invalid.
	pub fn parse(spec: &str) -> Option<Self> {
		let mut directives: Vec<Directive> = Vec::new();
		for piece in spec.split(',').filter(|piece| !piece.is_empty()) {
			match parse_piece(piece)? {
				Piece::Inert => {}
				Piece::Kept(directive) => {
					match directives.iter().position(|kept| {
						kept.target == directive.target && kept.field == directive.field
					}) {
						Some(index) => directives[index].level = directive.level,
						None => directives.push(directive),
					}
				}
			}
		}
		directives.sort_by(|a, b| sort_key(b).cmp(&sort_key(a)));
		Some(Self { directives })
	}

	/// Whether an event at `level` with `target` is shown. `has_field` says
	/// whether the event carries a field of that name.
	pub fn enabled(&self, level: &Level, target: &str, has_field: &dyn Fn(&str) -> bool) -> bool {
		self.directives
			.iter()
			.find(|directive| directive.applies(target, has_field))
			.is_some_and(|directive| *level <= directive.level)
	}

	/// The most verbose level any directive allows; `LevelFilter::OFF` when
	/// there is none.
	pub fn max_level(&self) -> LevelFilter {
		self.directives
			.iter()
			.fold(LevelFilter::OFF, |most, directive| {
				most.max(directive.level)
			})
	}
}

impl Directive {
	/// Whether this directive covers an event with `target` and the fields
	/// given by `has_field`.
	fn applies(&self, target: &str, has_field: &dyn Fn(&str) -> bool) -> bool {
		let target_ok = match &self.target {
			Some(prefix) => target.starts_with(prefix.as_str()),
			None => true,
		};
		let field_ok = match &self.field {
			Some(name) => has_field(name),
			None => true,
		};
		target_ok && field_ok
	}
}

/// The order key of a directive: longer targets first, then directives with a
/// field name, then the target and field strings. Used in descending order.
fn sort_key(directive: &Directive) -> (Option<usize>, bool, &str, &str) {
	(
		directive.target.as_ref().map(String::len),
		directive.field.is_some(),
		directive.target.as_deref().unwrap_or(""),
		directive.field.as_deref().unwrap_or(""),
	)
}

/// Scan one piece of a value. `None` when the piece is invalid.
///
/// Positions are byte offsets in the trimmed text, but slices are taken from
/// the untrimmed piece, as the measured table was produced that way. When a
/// slice does not fall on character boundaries the piece is invalid.
fn parse_piece(piece: &str) -> Option<Piece> {
	let trimmed = piece.trim();
	let mut state = State::Start;
	let mut target: Option<String> = None;
	let mut field: Option<String> = None;
	let mut has_span = false;
	let mut field_has_value = false;

	for (index, ch) in trimmed.char_indices() {
		let next = index + ch.len_utf8();
		state = match state {
			State::Start => {
				if ch == '[' {
					State::Span(next)
				} else if ch.is_alphanumeric() || matches!(ch, '-' | ':' | '_') {
					State::Word(index)
				} else {
					return None;
				}
			}
			State::Word(start) => {
				if ch == '=' {
					target = Some(piece.get(start..index)?.to_string());
					State::Level(next)
				} else if ch == '[' {
					target = Some(piece.get(start..index)?.to_string());
					State::Span(next)
				} else {
					State::Word(start)
				}
			}
			State::Span(start) => {
				if ch == ']' {
					piece.get(start..index)?;
					has_span = true;
					State::Target
				} else if ch == '{' {
					piece.get(start..index)?;
					if index > start {
						has_span = true;
					}
					State::Field(next)
				} else {
					State::Span(start)
				}
			}
			State::Field(start) => {
				if ch == '}' {
					let text = piece.get(start..index)?;
					if text.is_empty() {
						return None;
					}
					match text.split_once('=') {
						Some(_) => field_has_value = true,
						None => field = Some(text.to_string()),
					}
					State::Fields
				} else {
					State::Field(start)
				}
			}
			State::Fields => {
				if ch == ']' {
					State::Target
				} else {
					return None;
				}
			}
			State::Target => {
				if ch == '=' {
					State::Level(next)
				} else {
					return None;
				}
			}
			State::Level(start) => State::Level(start),
		};
	}

	let mut level = LevelFilter::TRACE;
	match state {
		State::Word(start) => {
			let word = piece.get(start..)?;
			match LevelFilter::from_str(word) {
				Ok(word_level) => {
					level = word_level;
					target = None;
				}
				Err(_) => target = Some(word.to_string()),
			}
		}
		State::Level(start) => {
			let text = piece.get(start..)?;
			if !text.is_empty() {
				level = LevelFilter::from_str(text).ok()?;
			}
		}
		State::Target => {}
		State::Start | State::Span(_) | State::Field(_) | State::Fields => return None,
	}

	if has_span || field_has_value {
		Some(Piece::Inert)
	} else {
		Some(Piece::Kept(Directive {
			target,
			field,
			level,
		}))
	}
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
