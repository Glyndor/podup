//! Seeded corpora for the differential tests: documents and scalar spellings
//! built from a small generator, so that a failure repeats.

use std::io::Write;

/// The variable that sets the seed of the generated corpora.
pub(super) const SEED_VARIABLE: &str = "PODUP_YAML_SEED";

/// The seed of a generated corpus: `PODUP_YAML_SEED` when it is set, else `default`.
/// A value that is set and is not a decimal `u64` stops the test, and so does zero:
/// a zero seed generates `"a"` only.
pub(super) fn seed(default: u64) -> u64 {
	let raw = std::env::var_os(SEED_VARIABLE).map(|text| {
		text.into_string()
			.unwrap_or_else(|text| panic!("{SEED_VARIABLE} is not UTF-8: {text:?}"))
	});
	seed_from(raw.as_deref(), default)
}

/// The seed for the variable's text `raw`, or `default` when it is not set. Zero is refused.
pub(super) fn seed_from(raw: Option<&str>, default: u64) -> u64 {
	match raw {
		None => default,
		Some(text) => text
			.parse()
			.ok()
			.filter(|&value| value != 0)
			.unwrap_or_else(|| panic!("{SEED_VARIABLE} is {text:?}, not a decimal u64")),
	}
}

/// Prints the seed of a generated corpus when the test that holds it panics, so
/// that the same documents can be generated again.
pub(super) struct SeedReport(pub(super) u64);

impl Drop for SeedReport {
	fn drop(&mut self) {
		if std::thread::panicking() {
			let line = format!(
				"generated documents of seed {} (set {SEED_VARIABLE} to repeat them)\n",
				self.0
			);
			let _ = std::io::stderr().write_all(line.as_bytes());
		}
	}
}

/// What one comparison compared, and what it left out by the domain rules and
/// by the triggers.
#[derive(Debug, Default)]
pub(super) struct Tally {
	pub(super) compared: usize,
	pub(super) out_of_domain: usize,
	pub(super) with_trigger: usize,
}

impl Tally {
	/// The line the run shows on stderr for this comparison.
	pub(super) fn line(&self, name: &str) -> String {
		format!(
			"{name}: compared {}, left out {} outside the domain and {} with a trigger",
			self.compared, self.out_of_domain, self.with_trigger
		)
	}

	/// Writes `line` on stderr. The line is seen with `--nocapture`, and when the
	/// test fails.
	pub(super) fn report(&self, name: &str) {
		let _ = writeln!(std::io::stderr(), "{}", self.line(name));
	}
}

/// A generator with a fixed seed.
pub(super) struct Rng(u64);

impl Rng {
	/// The state of the generator starts from `seed`. A zero state stays zero and
	/// repeats `"a"` forever, so zero starts from a fixed constant instead.
	pub(super) fn new(seed: u64) -> Self {
		Rng(if seed == 0 {
			0x9e37_79b9_7f4a_7c15
		} else {
			seed
		})
	}

	fn word(&mut self) -> u64 {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 7;
		self.0 ^= self.0 << 17;
		self.0
	}

	pub(super) fn below(&mut self, n: usize) -> usize {
		usize::try_from(self.word() % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
	}
}

/// Short documents of random pieces: plain text, the three line break forms,
/// multi-byte and control characters, and the characters YAML gives meaning.
pub(super) fn random_documents(seed: u64, count: usize) -> Vec<String> {
	const PIECES: &[&str] = &[
		"a", "bc", ": ", "- ", "\n", "\r\n", "\r", "#", " ", "\t", "é", "ü", "漢", "\u{1}",
		"\u{7f}", "\u{85}", "\u{fffe}", "\u{e000}", "\u{2028}", "\u{feff}", "x: 1",
	];
	let mut rng = Rng::new(seed);
	(0..count)
		.map(|_| {
			let pieces = 1 + rng.below(8);
			(0..pieces)
				.map(|_| PIECES[rng.below(PIECES.len())])
				.collect()
		})
		.collect()
}

/// Scalar spellings from random signs, prefixes, digit runs and the characters
/// a number may hold.
pub(super) fn random_scalars(seed: u64, count: usize) -> Vec<String> {
	const SIGNS: &[&str] = &["", "+", "-"];
	const PREFIXES: &[&str] = &["", "", "0x", "0o", "0b", "0X"];
	const CHARS: &[u8] = b"0123456789abcdefABCDEF._eE+-";
	let mut rng = Rng::new(seed);
	(0..count)
		.map(|_| {
			let mut text = String::from(SIGNS[rng.below(SIGNS.len())]);
			text.push_str(PREFIXES[rng.below(PREFIXES.len())]);
			for _ in 0..rng.below(21) {
				text.push(char::from(CHARS[rng.below(CHARS.len())]));
			}
			text
		})
		.collect()
}
