#![no_main]

//! Fuzz the dotenv parser (quote/escape handling, inline comments, multi-line
//! values), including strict rejection and agreement on accepted inputs.

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
	if let Ok(text) = std::str::from_utf8(data) {
		let lenient = podup::fuzz_api::dotenv_parse(text);
		let strict = podup::fuzz_api::dotenv_parse_strict(text);
		// The strict reader also ends a name at `:`, the lenient one only at `=`, so
		// the two may differ by design whenever a line's name ends at a `:`.
		if let (false, Ok(strict)) = (has_colon_name(text), strict) {
			assert_eq!(strict, lenient);
		}
	}
});

/// Whether some line's name ends at a `:` for the strict reader, mirroring its
/// line handling (BOM, blank and comment lines, `export ` prefix).
fn has_colon_name(text: &str) -> bool {
	let text = text.strip_prefix('\u{feff}').unwrap_or(text);
	text.lines().any(|raw| {
		let line = raw.trim_start();
		if line.is_empty() || line.starts_with('#') {
			return false;
		}
		let line = line
			.strip_prefix("export ")
			.map(str::trim_start)
			.unwrap_or(line);
		line.find(['=', ':'])
			.is_some_and(|at| line.as_bytes()[at] == b':')
	})
}
