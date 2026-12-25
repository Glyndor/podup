//! The folding of the line breaks inside a flow scalar, shared by quoted and plain
//! scalars. Follows libyaml's `scanner.c`; see `yaml/LICENSE-libyaml`.

/// Fold the line breaks read between two lines of a flow scalar into `value`,
/// then empty both strings. A caller calls this only when a break was read since
/// the last text; the pending blanks of a line without a break are its own.
///
/// The reader hands over a carriage return, a line feed, a CR LF pair and a NEL
/// as one line feed, so the other first breaks are U+2028 and U+2029. Three
/// cases: a line feed alone between two lines folds to a space; a line feed
/// followed by empty lines keeps those empty lines as line feeds; any other
/// first break is kept as it is, and the further breaks follow it. An empty
/// first break is not a no-op: a quoted scalar holds one after an escaped line
/// break (a backslash before the break joins the lines), and the empty lines
/// after that break still count.
pub(super) fn fold_breaks(
	leading_break: &mut String,
	trailing_breaks: &mut String,
	value: &mut String,
) {
	if leading_break == "\n" {
		if trailing_breaks.is_empty() {
			value.push(' ');
		} else {
			value.push_str(trailing_breaks);
		}
	} else {
		value.push_str(leading_break);
		value.push_str(trailing_breaks);
	}
	leading_break.clear();
	trailing_breaks.clear();
}
