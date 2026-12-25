//! Seeded corpora for the differential tests: documents and scalar spellings
//! built from a small generator, so that a failure repeats.

/// A generator with a fixed seed.
pub(super) struct Rng(u64);

impl Rng {
	pub(super) fn new(seed: u64) -> Self {
		Rng(seed)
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
