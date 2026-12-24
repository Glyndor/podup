//! The spelling of header names. Every decision of the filter compares names in the form `header_key` gives, and the
//! framing headers may not be spelt with `_` at all.

/// The headers that frame a message or decide its connection. An upstream may read `_` as `-`, so a spelling of one of
/// these with `_` would frame the message another way than the filter does; no client has a use for it.
const FRAMING: [&str; 6] = [
	"content-length",
	"transfer-encoding",
	"host",
	"connection",
	"upgrade",
	"expect",
];

/// The form a header name is compared in: ASCII lower case, with every `_` read as `-`.
///
/// CGI, FastCGI and WSGI servers turn both `-` and `_` into `_` in a variable name, so a name
/// and its underscore twin are the same header for every decision the filter makes.
pub(crate) fn header_key(name: &str) -> String {
	name.chars()
		.map(|c| {
			if c == '_' {
				'-'
			} else {
				c.to_ascii_lowercase()
			}
		})
		.collect()
}

/// Whether `name` is one of the framing headers, spelt with at least one `_`.
pub(crate) fn underscored_framing(name: &str) -> bool {
	name.contains('_') && FRAMING.contains(&header_key(name).as_str())
}

#[cfg(test)]
#[path = "header_tests.rs"]
mod tests;
