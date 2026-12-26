//! The family closed by construction. An oracle written here shares no code with `path.rs`: it applies the lenient
//! server's elementary behaviours, each re-implemented naively on strings, to every path of a corpus, in every sequence
//! of up to six of them. The filter must refuse every path the oracle reads as an admin path, and grant an upgrade
//! only when every oracle reading is under the listed prefix.

use std::collections::BTreeSet;
use std::time::Instant;

use crate::policy::Policy;
use crate::request::head;
use crate::request::judge::judge;
use crate::request::testkit::policy;
use crate::Refusal;

/// The tokens the corpus joins with `/` or with nothing. A backslash is sent as `%5c`, so every path reaches the rules,
/// not the parser; the two overlong encodings of `.` and `/` are sent as they are.
const TOKENS: [&str; 21] = [
	"admin", "x", "a", "..", ".", "...", "%2e%2e", "%5c", "\\", "%2f", "/", "//", ";p", "%20",
	"%09", "%0a", "%7f", "admin.", "admin%20", "%c0%ae", "%c0%af",
];

/// Whether `b` is a byte a lenient server may drop: the control bytes, the space and DEL.
fn ignorable(b: u8) -> bool {
	b <= 0x20 || b == 0x7f
}

/// Percent-decodes `raw` once, the way a server does, keeping every byte.
fn oracle_decode(raw: &str) -> Vec<u8> {
	let bytes = raw.as_bytes();
	let mut out = Vec::new();
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%' && i + 2 < bytes.len() {
			let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
			if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
				out.push(byte);
				i += 3;
				continue;
			}
		}
		out.push(bytes[i]);
		i += 1;
	}
	out
}

/// Backslashes read as slashes.
fn o_slashes(p: &[u8]) -> Vec<u8> {
	p.iter()
		.map(|&b| if b == b'\\' { b'/' } else { b })
		.collect()
}

/// Each segment cut at its first `;`.
fn o_names(p: &[u8]) -> Vec<u8> {
	p.split(|&b| b == b'/')
		.map(|s| s.split(|&b| b == b';').next().unwrap_or(b""))
		.collect::<Vec<_>>()
		.join(&b'/')
}

/// Runs of slashes collapsed to one.
fn o_collapse(p: &[u8]) -> Vec<u8> {
	let mut out = Vec::new();
	for &b in p {
		if b == b'/' && out.last() == Some(&b'/') {
			continue;
		}
		out.push(b);
	}
	out
}

/// Every ignorable byte dropped, wherever it stands.
fn o_controls(p: &[u8]) -> Vec<u8> {
	p.iter().copied().filter(|&b| !ignorable(b)).collect()
}

/// Trailing ignorable bytes dropped from each segment.
fn o_trailing_ignorables(p: &[u8]) -> Vec<u8> {
	let mut parts = Vec::new();
	for s in p.split(|&b| b == b'/') {
		let mut end = s.len();
		while end > 0 && ignorable(s[end - 1]) {
			end -= 1;
		}
		parts.push(&s[..end]);
	}
	parts.join(&b'/')
}

/// Trailing dots dropped from each segment.
fn o_trailing_dots(p: &[u8]) -> Vec<u8> {
	let mut parts = Vec::new();
	for s in p.split(|&b| b == b'/') {
		let mut end = s.len();
		while end > 0 && s[end - 1] == b'.' {
			end -= 1;
		}
		parts.push(&s[..end]);
	}
	parts.join(&b'/')
}

/// Dot segments resolved, splitting on the given separators; a `..` above the root is ignored, keeping what is left.
fn resolve_with(p: &[u8], separator: fn(u8) -> bool) -> Vec<u8> {
	let mut stack: Vec<&[u8]> = Vec::new();
	let mut last: &[u8] = b"";
	for part in p.split(|&b| separator(b)) {
		last = part;
		match part {
			b"" | b"." => {}
			b".." => {
				stack.pop();
			}
			s => stack.push(s),
		}
	}
	let mut out = vec![b'/'];
	out.extend(stack.join(&b'/'));
	if matches!(last, b"" | b"." | b"..") && !stack.is_empty() {
		out.push(b'/');
	}
	out
}

fn o_resolve_both(p: &[u8]) -> Vec<u8> {
	resolve_with(p, |b| b == b'/' || b == b'\\')
}

fn o_resolve_slash(p: &[u8]) -> Vec<u8> {
	resolve_with(p, |b| b == b'/')
}

/// The overlong encoding of an ASCII byte at the start of `bytes`, if there is one: the two-byte form of `C0 80..C1 BF`,
/// the three-byte form of `E0 80..9F xx` and the four-byte form of `F0 80..8F xx xx`, each continuation byte `80..BF`,
/// whose code point is below 0x80. Returns the byte and the length of its encoding.
fn overlong_at(bytes: &[u8]) -> Option<(u8, usize)> {
	let lead = *bytes.first()?;
	let (len, bits) = match lead {
		0xC0 | 0xC1 => (2, 0x1F),
		0xE0 => (3, 0x0F),
		0xF0 => (4, 0x07),
		_ => return None,
	};
	if bytes.len() < len {
		return None;
	}
	let mut code = u32::from(lead & bits);
	for &b in &bytes[1..len] {
		if !(0x80..=0xBF).contains(&b) {
			return None;
		}
		code = (code << 6) | u32::from(b & 0x3F);
	}
	(code < 0x80).then_some((code as u8, len))
}

/// Every overlong encoding of an ASCII byte replaced by that byte; everything else untouched.
fn o_overlong(p: &[u8]) -> Vec<u8> {
	let mut out = Vec::new();
	let mut i = 0;
	while i < p.len() {
		match overlong_at(&p[i..]) {
			Some((byte, len)) => {
				out.push(byte);
				i += len;
			}
			None => {
				out.push(p[i]);
				i += 1;
			}
		}
	}
	out
}

/// One of the oracle's behaviours: a path in, a path out.
type Pass = fn(&[u8]) -> Vec<u8>;

/// A decoded `?` or `#` ends the path; a path with neither is untouched.
fn o_at_query(p: &[u8]) -> Vec<u8> {
	p.iter()
		.position(|&b| b == b'?' || b == b'#')
		.map_or_else(|| p.to_vec(), |at| p[..at].to_vec())
}

/// The elementary behaviours the oracle applies, in no particular order.
const STEPS: [Pass; 10] = [
	o_slashes,
	o_names,
	o_collapse,
	o_controls,
	o_trailing_ignorables,
	o_trailing_dots,
	o_at_query,
	o_resolve_both,
	o_resolve_slash,
	o_overlong,
];

/// The raw path with the `;parameters` of each segment cut off before anything is decoded: the reading of a server that
/// cuts parameters first and decodes after.
fn oracle_cut(raw: &str) -> String {
	raw.split('/')
		.map(|segment| segment.split(';').next().unwrap_or(""))
		.collect::<Vec<_>>()
		.join("/")
}

/// Every reading the oracle gets from the raw path: the decoded path and the raw path with its parameters cut first (two
/// starts), and every result of at most six of the behaviours applied one after the other, from either start. A breadth-first walk with a visited set reaches exactly the same byte strings.
fn oracle_readings(raw: &str) -> BTreeSet<Vec<u8>> {
	let starts = BTreeSet::from([oracle_decode(raw), oracle_decode(&oracle_cut(raw))]);
	let mut seen = starts.clone();
	let mut frontier: Vec<Vec<u8>> = starts.into_iter().collect();
	for _ in 0..6 {
		let mut next = Vec::new();
		for path in &frontier {
			for step in STEPS {
				let reading = step(path);
				if seen.insert(reading.clone()) {
					next.push(reading);
				}
			}
		}
		frontier = next;
	}
	seen
}

/// The corpus: every path of up to three tokens joined with `/` or with nothing (so a token can share a segment with its
/// neighbour), and every four-token path joined with `/` at a fixed stride. Deterministic.
fn corpus() -> Vec<String> {
	let render = |seq: &[usize], gaps: &[&str]| {
		let mut joined = String::new();
		for (index, token) in seq.iter().enumerate() {
			if index > 0 {
				joined.push_str(gaps[index - 1]);
			}
			joined.push_str(TOKENS[*token]);
		}
		format!("/{joined}").replace('\\', "%5c")
	};
	let mut out = vec![render(&[], &[])];
	for length in 1..=3usize {
		let mut count = 1usize;
		for _ in 0..length {
			count *= TOKENS.len();
		}
		for index in 0..count {
			let mut rest = index;
			let seq: Vec<usize> = (0..length)
				.map(|_| {
					let token = rest % TOKENS.len();
					rest /= TOKENS.len();
					token
				})
				.collect();
			for gap_bits in 0..(1usize << (length - 1)) {
				let gaps: Vec<&str> = (0..length - 1)
					.map(|bit| if gap_bits >> bit & 1 == 1 { "" } else { "/" })
					.collect();
				out.push(render(&seq, &gaps));
			}
		}
	}
	let mut level: Vec<Vec<usize>> = vec![Vec::new()];
	for depth in 1..=4 {
		let mut next = Vec::new();
		for seq in &level {
			for token in 0..TOKENS.len() {
				let mut longer = seq.clone();
				longer.push(token);
				next.push(longer);
			}
		}
		level = next;
		if depth == 4 {
			for (index, seq) in level.iter().enumerate() {
				if index % 12 == 0 {
					out.push(render(seq, &["/", "/", "/"]));
				}
			}
		}
	}
	out
}

/// Judges one request for `path` with `policy`: `Ok` when the request passes the rules, the refusal otherwise.
fn judged(policy: &Policy, path: &str, upgrade: bool) -> Result<(), Refusal> {
	let headers = if upgrade {
		"Upgrade: websocket\r\nConnection: upgrade\r\n"
	} else {
		""
	};
	let bytes = format!("GET {path} HTTP/1.1\r\nHost: www.example.com\r\n{headers}\r\n");
	match head::parse(bytes.as_bytes(), Some(16_384), Some(100)) {
		Ok(Some(request)) => judge(policy, &request).map(|_| ()),
		Ok(None) => Err(Refusal::new("incomplete", 400)),
		Err(refusal) => Err(refusal),
	}
}

/// Whether `reading` is `/admin`, or under `/admin/` when the rule is a prefix.
fn is_admin(reading: &[u8], prefix: bool) -> bool {
	reading == b"/admin" || (prefix && reading.starts_with(b"/admin/"))
}

/// Whether `reading` is under `/ws` on a segment boundary.
fn under_ws(reading: &[u8]) -> bool {
	reading == b"/ws" || reading.starts_with(b"/ws/")
}

#[test]
// The measurements and the counter-examples are printed for the report (run with `--nocapture`).
#[allow(clippy::disallowed_macros)]
fn an_admin_reading_of_any_path_is_refused_and_an_upgrade_needs_every_reading_under_the_prefix() {
	let mut paths = corpus();
	// The shapes whose reading comes from the raw path cut before decoding, which the corpus's joins do not make.
	paths.extend(
		[
			"/;%2fx/admin",
			"/foo;a%2fb/admin",
			"/;%2F../admin",
			"/x;%5c..%5c/admin",
			"/a;%2f/..;/admin",
			"/;%252fx/admin",
		]
		.map(str::to_string),
	);
	let path_rule = policy("deny a.x path=/admin\n");
	let prefix_rule = policy("deny a.x prefix=/admin\n");
	let upgrade_rule = policy("upgrade allow websocket /ws\n");
	let mut counter_examples = Vec::new();
	let mut granted_outside = Vec::new();
	for raw in &paths {
		let readings = oracle_readings(raw);
		for (rule, name, prefix) in [(&path_rule, "path", false), (&prefix_rule, "prefix", true)] {
			if readings.iter().any(|r| is_admin(r, prefix)) && judged(rule, raw, false).is_ok() {
				counter_examples.push(format!("{name}=/admin passed {raw}: {readings:?}"));
			}
		}
		if judged(&upgrade_rule, raw, true).is_ok() && !readings.iter().all(|r| under_ws(r)) {
			granted_outside.push(format!("upgrade granted {raw}: {readings:?}"));
		}
	}
	println!(
		"corpus {} paths; admin counter-examples {}; upgrade grants outside the prefix {}",
		paths.len(),
		counter_examples.len(),
		granted_outside.len()
	);
	for line in counter_examples.iter().chain(&granted_outside).take(5) {
		println!("{line}");
	}
	assert!(
		counter_examples.is_empty() && granted_outside.is_empty(),
		"{} counter-examples, the first: {:?}",
		counter_examples.len() + granted_outside.len(),
		counter_examples.first().or(granted_outside.first())
	);
}

#[test]
// The measurements and the counter-examples are printed for the report (run with `--nocapture`).
#[allow(clippy::disallowed_macros)]
fn the_cost_of_judging_is_printed() {
	let rules =
		policy("deny a.x path=/admin\ndeny b.x prefix=/internal/\nupgrade allow websocket /ws\n");
	let ordinary: Vec<String> = (0..10_000)
		.map(|i| format!("/api/v1/items/{i}/detail?page={}", i % 7))
		.collect();
	let mut state = 0x2545_f491_4f6c_dd1du64;
	let hostile: Vec<String> = (0..10_000)
		.map(|_| {
			let mut path = String::new();
			for _ in 0..(4 + state % 8) {
				state ^= state << 13;
				state ^= state >> 7;
				state ^= state << 17;
				path.push('/');
				path.push_str(TOKENS[(state % TOKENS.len() as u64) as usize]);
			}
			path.replace('\\', "%5c")
		})
		.collect();
	for (name, set) in [("ordinary", &ordinary), ("hostile", &hostile)] {
		let started = Instant::now();
		let mut refused = 0usize;
		for raw in set {
			if judged(&rules, raw, false).is_err() {
				refused += 1;
			}
		}
		println!(
			"{name}: 10000 paths judged in {:?}, {refused} refused",
			started.elapsed()
		);
	}
	let mut largest = 0usize;
	for raw in ordinary.iter().chain(&hostile) {
		if let Ok(Some(request)) = head::parse(
			format!("GET {raw} HTTP/1.1\r\nHost: www.example.com\r\n\r\n").as_bytes(),
			Some(16_384),
			Some(100),
		) {
			largest = largest.max(request.target.views().len());
		}
	}
	println!("largest closure seen: {largest} readings");
}

#[path = "path_closure_starts_tests.rs"]
mod starts;

#[path = "path_closure_pinned_tests.rs"]
mod pinned;

#[path = "path_closure_budget_tests.rs"]
mod budget;

#[path = "path_closure_forms_tests.rs"]
mod forms;

#[test]
fn a_decoded_question_mark_or_hash_ends_the_path_in_a_reading() {
	let views = |target: &str| crate::request::path::parse(target).unwrap().views();
	assert!(views("/secret.php%3f").contains(&b"/secret.php".to_vec()));
	assert!(views("/secret.php%23").contains(&b"/secret.php".to_vec()));
	assert!(views("/a%3fb").contains(&b"/a".to_vec()));
	assert!(views("/a%3fb").contains(&b"/a?b".to_vec()));
}
