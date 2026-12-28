//! The request target: what it may hold, and the readings of its path that the rules look at.
//!
//! A lenient server reads a path through a few elementary behaviours: it decodes the escapes, drops the `;parameters`
//! of each segment, collapses runs of slashes, reads a backslash as a separator, drops the control bytes and the space
//! (the ignorable bytes), drops the trailing ignorable bytes and the trailing dots of a segment, and resolves the dot
//! segments. Every reading the filter judges is the closure of the decoded path under these steps, applied in any
//! order, and the closure is computed once per request, in `parse`.
//!
//! # What a path rule reads
//!
//! A path rule (`deny` with `path=`, `prefix=`, `last=`, `segment=`, `suffix=`, `segment-suffix=`, `segment-prefix=`,
//! `segment-contains=`,
//! and an `upgrade allow` prefix) is tried against every reading of the path. A reading is what a lenient server might
//! read the path as. The filter models these behaviours, and a reading is any result of them applied in any order:
//!
//! - the path with each `%XX` decoded once (a `%` without two hex digits is malformed);
//! - each segment cut at its first `;` (the parameters);
//! - runs of `/` collapsed to one;
//! - a backslash read as a `/`;
//! - an overlong UTF-8 encoding of an ASCII byte (`C0 AE`, `E0 80 AE`, `F0 80 80 AE`) read as that byte;
//! - every control byte and the space dropped wherever it stands;
//! - the trailing control bytes and spaces of each segment dropped;
//! - the trailing dots of each segment dropped;
//! - a decoded `?` or `#` ends the path, and the rest of the request is the query string;
//! - dot segments resolved, with a backslash as a separator, and with `/` as the only separator.
//!
//! The two starting readings. A lenient server may cut the `;parameters` of a segment before it decodes the path, or after:
//! the raw segment `;%2fx` is all parameters and cuts to nothing, but decoded first it is `;/x`, and its cut leaves `/x`.
//! So the closure starts from two paths: the decoded path, and the raw path with the `;parameters` of each segment cut
//! before anything is decoded, decoded, when that is another path (only a literal `;` makes the two differ). Both starts
//! are judged under the same view limit and work budget, with the same checks for a broken escape and a NUL, and every
//! reading of either one is a reading of the path.
//!
//! A reading in which a `..` climbs above the root keeps what is left of the path. A deny rule matches a path when any
//! reading matches; deny clauses compare ASCII letters case-insensitively. An upgrade is granted only when every reading
//! is under the listed prefix on a segment boundary, with no climb. A path with more than 128 readings, or whose steps
//! would copy more than the budget bytes, is refused as `core.malformed`, and so is a path with a NUL in any reading (a NUL
//! is also refused when the request carries one). The budget is `MAX_WORK`, raised with the head limit of the policy (see
//! `judge::work_budget`): a path the policy lets in is judged, not refused for its size.
//!
//! What a form rule reads. A `form=` rule holds for a request when its shape holds on the target as received (its decoded
//! path) or on any reading the closure lists, intermediate candidates included, so a form is judged on the same set the
//! path rules are judged on. Two forms are read from the received target alone: `encoded-separator`, which is about the
//! spelling the request uses (a reading has no spelling), and `double-encoding`, a `%` that survives one decoding (no
//! reading adds one). Both are computed before the fast path, since a plain path may hold them (`/a%2fb`). A path
//! refused for its budget or its reading cap shows no form: it is refused as `core.malformed` before a form is read.
//!
//! Not modelled, on purpose. A Windows reading is not: an NTFS stream name (`/admin::$DATA`), an 8.3 short name or a
//! device name passes a `path=` rule written for the plain name. Unicode normalisation and look-alike characters are
//! not: a full-width solidus or full stop (`%ef%bc%8f`, `%ef%bc%8e`) is neither a separator nor a dot here. Neither is a
//! `%u` escape, which the parser refuses as malformed, nor a segment of three or more dots, which is not a dot segment.
//! An operator who fronts a server that reads these refuses them with a `deny` on the bytes, or with `form=invalid-utf8`,
//! `form=encoded-control`, `form=encoded-separator` or `form=double-encoding` where one of those forms covers them, or
//! normalises the path at the upstream before it is compared.

use std::collections::HashSet;

use crate::policy::Form;
use crate::Refusal;

/// A target that was accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
	/// The path as sent; `*` for `OPTIONS *`.
	pub raw_path: String,
	/// The query as sent, without the `?`.
	pub query: Option<String>,
	/// The path with every `%XX` decoded once; empty for `*`.
	pub decoded: Vec<u8>,
	/// `decoded` with `\\` as `/`, repeated `/` collapsed and `.` and `..` resolved.
	pub normal: Vec<u8>,
}

/// One reading of a path: what a server that takes the steps of the closure reads, and whether a `..` in the chain
/// climbed above the root (the reading then keeps what is left of the path).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Reading {
	pub(crate) bytes: Vec<u8>,
	pub(crate) climbed: bool,
}

/// Reads an origin-form target, or `*`.
///
/// # Errors
///
/// `core.target` for any other form, `core.malformed` for a byte or an escape that is not allowed, for a decoded NUL
/// (no request carries one, and a server that stops at it would read another path), and for a path whose closure has
/// more than `MAX_VIEWS` readings (the filter refuses what it cannot judge in full).
pub fn parse(target: &str) -> Result<Target, Refusal> {
	if target == "*" {
		return Ok(Target {
			raw_path: target.to_string(),
			query: None,
			decoded: Vec::new(),
			normal: Vec::new(),
		});
	}
	if !target.starts_with('/') {
		return Err(Refusal::new("core.target", 400));
	}
	let malformed = || Refusal::new("core.malformed", 400);
	let (path, query) = match target.split_once('?') {
		Some((path, query)) => (path, Some(query)),
		None => (target, None),
	};
	let path_byte = |b: u8| b.is_ascii_graphic() && !b"#\\\"<>".contains(&b);
	if !path.bytes().all(path_byte)
		|| query.is_some_and(|q| !q.bytes().all(|b| b.is_ascii_graphic() && b != b'#'))
	{
		return Err(malformed());
	}
	let (decoded, broken) = decode(path.as_bytes());
	if broken {
		return Err(malformed());
	}
	// A NUL is refused in every reading: no request carries one, and a service that stops at it would read the path
	// differently from the filter. A `%2500` decodes once to the text `%00`, which is not a NUL and is kept.
	if decoded.contains(&0) {
		return Err(malformed());
	}
	let normal = walk(&decoded, true).0;
	Ok(Target {
		raw_path: path.to_string(),
		query: query.map(str::to_string),
		decoded,
		normal,
	})
}

/// Whether some non-empty pair has the name of an earlier pair, the name being read by `name`. A name with a `[` is a
/// list key: a plain name `a` repeats a bracketed name whose text before its first `[` is `a` (`a[]`, `a[0]`), but two
/// bracketed names repeat only when their whole text is equal, as a form sends a list as `a[x]=1&a[y]=2`.
fn repeats<'a>(pairs: impl Iterator<Item = &'a str>, name: fn(&str) -> Vec<u8>) -> bool {
	let (mut seen, mut slots) = (HashSet::<Vec<u8>>::new(), HashSet::<Vec<u8>>::new());
	pairs.filter(|pair| !pair.is_empty()).any(|pair| {
		let name = name(pair);
		let slot = name.split(|b| *b == b'[').next().unwrap_or_default();
		if slot.len() == name.len() {
			slots.contains(slot) || !seen.insert(name)
		} else {
			slots.insert(slot.to_vec());
			seen.contains(slot) || !seen.insert(name)
		}
	})
}

/// The name of a pair under readings (a) and (b): what stands before its first raw `=`, decoded, with `+` as a space.
fn raw_name(pair: &str) -> Vec<u8> {
	let name = pair.split('=').next().unwrap_or(pair).replace('+', " ");
	decode(name.as_bytes()).0
}

/// The name of a pair under reading (c): the pair decoded whole, then what stands before its first `=`.
fn whole_name(pair: &str) -> Vec<u8> {
	let decoded = decode(pair.replace('+', " ").as_bytes()).0;
	Vec::from(decoded.split(|b| *b == b'=').next().unwrap_or_default())
}

/// Decodes every `%XX` once. A `%` without two hex digits stays as it is and sets the second value.
fn decode(text: &[u8]) -> (Vec<u8>, bool) {
	let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
	let mut out = Vec::with_capacity(text.len());
	let mut broken = false;
	let mut rest = text;
	while let Some((&byte, tail)) = rest.split_first() {
		rest = tail;
		if byte != b'%' {
			out.push(byte);
			continue;
		}
		match (hex(tail.first()), hex(tail.get(1))) {
			(Some(high), Some(low)) => {
				out.push(u8::try_from(high * 16 + low).unwrap_or(b'%'));
				rest = tail.get(2..).unwrap_or_default();
			}
			_ => {
				broken = true;
				out.push(byte);
			}
		}
	}
	(out, broken)
}

/// The path normalised as a server does, and whether a `..` climbed above the root. A backslash is a separator when
/// `backslash` is set, and only `/` is one otherwise.
fn walk(path: &[u8], backslash: bool) -> (Vec<u8>, bool) {
	let is_separator = |b: &u8| *b == b'/' || (backslash && *b == b'\\');
	let mut kept: Vec<&[u8]> = Vec::new();
	let mut open = false;
	let mut climbed = false;
	for part in path.split(is_separator) {
		open = matches!(part, b"" | b"." | b"..");
		match part {
			b"" | b"." => {}
			b".." => {
				if kept.pop().is_none() {
					climbed = true;
				}
			}
			_ => kept.push(part),
		}
	}
	let mut out = vec![b'/'];
	out.extend(kept.join(&b'/'));
	if open && !kept.is_empty() {
		out.push(b'/');
	}
	(out, climbed)
}

/// A byte a lenient server may drop: every byte up to and including the space, and DEL. That covers the space, the
/// tab, the line feed, the carriage return, the vertical tab, the form feed and the other C0 controls.
fn ignorable(byte: u8) -> bool {
	byte <= 0x20 || byte == 0x7f
}

/// The segment without its trailing ignorable bytes, its dots kept.
fn strip_ignorables(segment: &[u8]) -> &[u8] {
	let end = segment
		.iter()
		.rposition(|b| !ignorable(*b))
		.map_or(0, |last| last + 1);
	&segment[..end]
}

/// The segment without its trailing dots.
fn strip_dots(segment: &[u8]) -> &[u8] {
	let end = segment
		.iter()
		.rposition(|b| *b != b'.')
		.map_or(0, |last| last + 1);
	&segment[..end]
}

/// The segment without the trailing bytes that make two programs read it differently: its trailing dots and its
/// trailing ignorable bytes, in either order.
pub(crate) fn trimmed_segment(segment: &[u8]) -> &[u8] {
	let mut end = segment.len();
	while end > 0 && (segment[end - 1] == b'.' || ignorable(segment[end - 1])) {
		end -= 1;
	}
	&segment[..end]
}

/// The path with `strip` applied to every segment, the segments joined with `/`.
fn per_segment(path: &[u8], strip: fn(&[u8]) -> &[u8]) -> Vec<u8> {
	let parts: Vec<&[u8]> = path.split(|b| *b == b'/').map(strip).collect();
	parts.join(&b'/')
}

/// An elementary behaviour of a lenient server, a pure function of the path. `Resolve` also says whether a `..`
/// climbed above the root.
#[derive(Clone, Copy)]
enum Step {
	Plain(fn(&[u8]) -> Vec<u8>),
	Resolve(fn(&[u8]) -> (Vec<u8>, bool)),
	/// A step that makes a reading only of a path it acts on: `None` makes none, so a path it does not act on costs
	/// nothing more than before.
	Acting(fn(&[u8]) -> Option<Vec<u8>>),
}

/// Every elementary behaviour the closure applies. Adding one here adds its readings to every path, so the bound and
/// the oracle of the tests (`path_closure_tests.rs`) follow it.
const STEPS: [Step; 10] = [
	Step::Plain(slashes),
	Step::Plain(names),
	Step::Plain(collapse),
	Step::Plain(controls),
	Step::Plain(overlong),
	Step::Plain(trailing_ignorables),
	Step::Plain(trailing_dots),
	Step::Acting(at_query),
	Step::Resolve(resolve_either),
	Step::Resolve(resolve_slash),
];

/// A backslash read as a slash.
fn slashes(path: &[u8]) -> Vec<u8> {
	path.iter()
		.map(|b| if *b == b'\\' { b'/' } else { *b })
		.collect()
}

/// The raw path with the `;parameters` of each segment cut off, segments split on `/` alone and nothing decoded yet.
fn cut_parameters(raw: &[u8]) -> Vec<u8> {
	let parts: Vec<&[u8]> = raw.split(|b| *b == b'/').map(name).collect();
	parts.join(&b'/')
}

/// The `;parameters` of each segment removed.
fn names(path: &[u8]) -> Vec<u8> {
	let parts: Vec<&[u8]> = path.split(|b| *b == b'/').map(name).collect();
	parts.join(&b'/')
}

/// A decoded `?` or `#` ends the path: a server that decodes the escape and then reads the query separator there reads
/// what is before it as the path, and the rest as the query string. A server that keeps the byte in the file name reads
/// another path, and that reading is already one of the readings. A path with neither byte has no such reading.
fn at_query(path: &[u8]) -> Option<Vec<u8>> {
	path.iter()
		.position(|b| *b == b'?' || *b == b'#')
		.map(|at| path[..at].to_vec())
}

/// Runs of slashes collapsed to one.
fn collapse(path: &[u8]) -> Vec<u8> {
	let mut out = Vec::with_capacity(path.len());
	for &byte in path {
		if byte == b'/' && out.last() == Some(&b'/') {
			continue;
		}
		out.push(byte);
	}
	out
}

/// Every ignorable byte dropped, wherever it stands.
fn controls(path: &[u8]) -> Vec<u8> {
	path.iter().copied().filter(|b| !ignorable(*b)).collect()
}

/// The trailing ignorable bytes of each segment dropped.
fn trailing_ignorables(path: &[u8]) -> Vec<u8> {
	per_segment(path, strip_ignorables)
}

/// The trailing dots of each segment dropped.
fn trailing_dots(path: &[u8]) -> Vec<u8> {
	per_segment(path, strip_dots)
}

/// The overlong encoding of an ASCII byte at the start of `bytes`, if there is one: the two-byte form `C0 80..C1 BF`,
/// the three-byte form `E0 80..9F xx` and the four-byte form `F0 80..8F xx xx` (each continuation byte `80..BF`) whose
/// code point is below 0x80. Returns the byte and the length of its encoding.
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
fn overlong(path: &[u8]) -> Vec<u8> {
	let mut out = Vec::with_capacity(path.len());
	let mut i = 0;
	while i < path.len() {
		match overlong_at(&path[i..]) {
			Some((byte, len)) => {
				out.push(byte);
				i += len;
			}
			None => {
				out.push(path[i]);
				i += 1;
			}
		}
	}
	out
}

/// The dot segments resolved, a backslash being a separator.
fn resolve_either(path: &[u8]) -> (Vec<u8>, bool) {
	walk(path, true)
}

/// The dot segments resolved, `/` being the only separator: a server that keeps an encoded backslash inside its
/// segment reads the path this way.
fn resolve_slash(path: &[u8]) -> (Vec<u8>, bool) {
	walk(path, false)
}

/// The most readings a path may have. The largest closure of the oracle's corpus (`path_closure_tests.rs`) is 76
/// readings, so every corpus path fits; a path with more is refused as malformed, so no rule sees an unbounded list.
const MAX_VIEWS: usize = 128;

/// The floor of the budget: the most bytes the steps of the closure may copy for one path when the policy says nothing
/// more. The judge raises it with the head the policy allows, so a path the policy lets in is judged and not refused
/// (see `judge::work_budget`). Measured: the worst honest path copies 51.9 bytes of work for each byte of its path
/// (a dot segment, an escaped `;`, an encoded space and an encoded backslash: 12 readings, 845,914 bytes for a path of
/// 16,286 bytes; 59.2 per byte with a literal `;` as well, which adds a second start), so a path the default head limit
/// admits, 16,337 bytes at most, copies about 960 KB, above this floor, and the judge's budget for it is the raised one.
/// The largest closure of the corpus copies 6 KiB, and the review's hostile shape copies 12.6 MB at 14,032 bytes.
pub(crate) const MAX_WORK: usize = 1 << 19;

/// How many bytes of work a path may cost for each byte of its head, the head the policy allows. Measured: the largest
/// honest path costs 59.2 bytes of work for each byte of its path: `/a./b;c%20d%5ce` repeated to 16,290 bytes (a dot
/// segment, a literal `;`, an encoded space and an encoded backslash; 12 readings; 2 starts; 964,368 bytes of work).
/// 64 is the next power of two above it. The review's hostile shape costs about 900 bytes of work per byte and stays
/// refused.
pub(crate) const WORK_PER_HEAD_BYTE: usize = 64;

/// The budget of a path when the policy turns the head limit off: the head is then `HEAD_CAP` (1 MiB, the most the
/// parser reads), so 64 MiB. One request is judged at a time, so the filter holds at most this much for readings,
/// whatever the number of connections: the judge is synchronous on the runtime's one thread, the readings are dropped
/// when it returns, and a connection keeps only its head and its verdict.
pub(crate) const WORK_WITHOUT_HEAD_LIMIT: usize = crate::HEAD_CAP * WORK_PER_HEAD_BYTE;

/// The readings of a path, and the bytes the steps copied to make them (the `work`).
pub(crate) struct Closure {
	pub(crate) readings: Vec<Reading>,
	// Read by the measurements of the tests; the rules judge the readings alone.
	#[cfg_attr(not(test), allow(dead_code))]
	pub(crate) work: usize,
}

/// The closure of `decoded` under `STEPS`: `decoded` first, then every reading the steps reach, each once, with the
/// climb of the chain that reached it. `None` when there are more than `limit` readings, or when the steps would copy
/// more than `budget` bytes in all (every reading a step produces counts its length, duplicates included). A path that
/// has no bytes has no readings.
fn closure(starts: &[&[u8]], limit: usize, budget: usize) -> Option<Closure> {
	// Each start is a reading of its own; the steps then reach from all of them. Empty starts have no readings.
	let mut work = 0usize;
	// Duplicates are found by hashing, so the cost of a candidate is its length, not its length times the readings.
	let mut seen: HashSet<Reading> = HashSet::new();
	let mut found: Vec<Reading> = Vec::new();
	for start in starts.iter().filter(|start| !start.is_empty()) {
		work += start.len();
		if work > budget {
			return None;
		}
		let reading = Reading {
			bytes: start.to_vec(),
			climbed: false,
		};
		if seen.insert(reading.clone()) {
			if found.len() == limit {
				return None;
			}
			found.push(reading);
		}
	}
	let mut next = 0;
	while next < found.len() {
		let current = found[next].clone();
		next += 1;
		for step in STEPS {
			let reading = match step {
				Step::Plain(apply) => Reading {
					bytes: apply(&current.bytes),
					climbed: current.climbed,
				},
				Step::Resolve(apply) => {
					let (bytes, climbed) = apply(&current.bytes);
					Reading {
						bytes,
						climbed: current.climbed || climbed,
					}
				}
				Step::Acting(apply) => match apply(&current.bytes) {
					Some(bytes) => Reading {
						bytes,
						climbed: current.climbed,
					},
					None => continue,
				},
			};
			work += reading.bytes.len();
			if work > budget {
				return None;
			}
			if seen.insert(reading.clone()) {
				if found.len() == limit {
					return None;
				}
				found.push(reading);
			}
		}
	}
	Some(Closure {
		readings: found,
		work,
	})
}

/// The fast-path predicate. True when no step of `STEPS` acts on the decoded path, so that its one reading is the path
/// itself: no `;` (names), no `\` (slashes), no `//` (collapse), no `?` or `#` (at_query), no byte up to the space or DEL
/// (controls, trailing
/// ignorables, overlong encodings, which are all bytes from 0x80 up), no segment that is `.` or `..` or ends in a dot
/// (the dot segments, trailing dots). `the_fast_path_predicate_implies_one_reading` proves that whenever it holds, the
/// full closure yields exactly the path, and that it holds for some of the corpus.
fn is_plain(path: &[u8]) -> bool {
	if path.first() != Some(&b'/') {
		return false;
	}
	if path
		.iter()
		.any(|&b| b == b';' || b == b'\\' || b <= 0x20 || b >= 0x7f || b == b'?' || b == b'#')
	{
		return false;
	}
	if path.windows(2).any(|pair| pair == b"//") {
		return false;
	}
	path.split(|&b| b == b'/')
		.all(|segment| segment != b"." && segment != b".." && !segment.ends_with(b"."))
}

/// The `;parameters` of a segment removed: what precedes its first `;`.
pub(crate) fn name(segment: &[u8]) -> &[u8] {
	segment.split(|b| *b == b';').next().unwrap_or(segment)
}

/// What the judge needs of a path, computed once per request: its readings, and the forms it shows.
pub(crate) struct Judged {
	pub(crate) readings: Vec<Reading>,
	/// The same readings in ASCII lower case: a path rule compares them, and the copy is made once per request.
	pub(crate) views: Vec<Vec<u8>>,
	/// How many lower-case conversions made the `views` (one per reading).
	pub(crate) lowered: usize,
	pub(crate) forms: FormSet,
}

/// The forms a path shows, as a set. A form holds for a request when it holds on the target as received, or on at
/// least one reading the closure lists, every candidate the steps produced included. Two forms are read from the target
/// alone: `encoded-separator`, which is about the spelling the request uses (a reading has no spelling), and
/// `double-encoding`, a `%` that survives one decoding (a reading adds no `%` the decoded path does not have). Both can
/// hold on a plain path (`/a%2fb`, `/%252f`), so they are computed before the fast path, from the target as received.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FormSet(u8);

impl FormSet {
	/// The forms the target as received shows, and the forms its readings show.
	fn of(target: &Target, readings: &[Reading]) -> FormSet {
		let mut set = FormSet::default();
		for form in ALL_FORMS {
			let holds = match form {
				Form::EncodedSeparator => {
					let raw = target.raw_path.to_ascii_lowercase();
					raw.contains("%2f") || raw.contains("%5c")
				}
				Form::DoubleEncoding => double_encoded(&target.decoded),
				other => {
					detects(other, &target.decoded)
						|| readings
							.iter()
							.any(|reading| detects(other, &reading.bytes))
				}
			};
			if holds {
				set.0 |= bit(form);
			}
		}
		set
	}

	/// Whether the form is in the set.
	pub(crate) fn contains(self, form: Form) -> bool {
		self.0 & bit(form) != 0
	}
}

/// Every form, in the order of `FormSet`'s bits.
const ALL_FORMS: [Form; 7] = [
	Form::DoubleSlash,
	Form::DotSegment,
	Form::EncodedSeparator,
	Form::DoubleEncoding,
	Form::EncodedControl,
	Form::TrailingDotSpace,
	Form::InvalidUtf8,
];

/// The bit of a form in a `FormSet`.
fn bit(form: Form) -> u8 {
	1 << match form {
		Form::DoubleSlash => 0,
		Form::DotSegment => 1,
		Form::EncodedSeparator => 2,
		Form::DoubleEncoding => 3,
		Form::EncodedControl => 4,
		Form::TrailingDotSpace => 5,
		Form::InvalidUtf8 => 6,
	}
}

/// The forms a reading (or the decoded target) shows, by the detector of each form that reads bytes. The two raw forms
/// are not here: see `FormSet`.
fn detects(form: Form, bytes: &[u8]) -> bool {
	let segments = || bytes.split(|b| *b == b'/' || *b == b'\\').map(name);
	match form {
		Form::DoubleSlash => bytes.windows(2).any(|pair| pair == b"//"),
		Form::DotSegment => segments().any(|s| s == b"." || s == b".."),
		Form::EncodedControl => bytes.iter().any(|b| *b < 0x20 || *b == 0x7f),
		Form::TrailingDotSpace => segments()
			.filter(|s| *s != b"." && *s != b"..")
			.any(|s| s.ends_with(b".") || s.ends_with(b" ")),
		Form::InvalidUtf8 => std::str::from_utf8(bytes).is_err(),
		Form::EncodedSeparator | Form::DoubleEncoding => false,
	}
}

/// Whether a `%` survives one decoding of the path, followed by two hex digits: a second layer of encoding.
fn double_encoded(decoded: &[u8]) -> bool {
	decoded
		.windows(3)
		.any(|w| w[0] == b'%' && w[1..].iter().all(u8::is_ascii_hexdigit))
}

impl Target {
	/// The readings of the path a rule is tried against; none for `*`. See `closure`. The judge asks for them once per
	/// request, after the host is checked. A path that `is_plain` has one reading, which is the path, and costs no
	/// closure. A path over the bound or the budget, or with a NUL in a reading, is refused as `core.malformed`.
	pub(crate) fn readings(&self) -> Result<Vec<Reading>, Refusal> {
		self.readings_with(MAX_WORK)
	}

	/// The same, with the work budget the policy allows (see `judge::work_budget`).
	pub(crate) fn readings_with(&self, budget: usize) -> Result<Vec<Reading>, Refusal> {
		let malformed = || Refusal::new("core.malformed", 400);
		if self.decoded.is_empty() {
			return Ok(Vec::new());
		}
		if is_plain(&self.decoded) {
			return Ok(vec![Reading {
				bytes: self.decoded.clone(),
				climbed: false,
			}]);
		}
		let starts = self.starts()?;
		let starts: Vec<&[u8]> = starts.iter().map(Vec::as_slice).collect();
		let Some(found) = closure(&starts, MAX_VIEWS, budget) else {
			return Err(malformed());
		};
		// An overlong NUL (`C0 80`) becomes a NUL in a reading: a reading that holds one is refused the same way.
		if found
			.readings
			.iter()
			.any(|reading| reading.bytes.contains(&0))
		{
			return Err(malformed());
		}
		Ok(found.readings)
	}

	/// The bytes of every reading, `decoded` first.
	pub fn views(&self) -> Vec<Vec<u8>> {
		self.readings()
			.map(|readings| readings.into_iter().map(|r| r.bytes).collect())
			.unwrap_or_default()
	}

	/// The path when both readings agree on it; an allow needs this.
	pub fn agreed(&self) -> Option<&[u8]> {
		(self.decoded == self.normal && !self.decoded.is_empty()).then_some(&self.decoded)
	}

	/// The readings and the forms the path shows, computed once per request (see `FormSet`).
	pub(crate) fn judged(&self) -> Result<Judged, Refusal> {
		self.judged_with(MAX_WORK)
	}

	/// The starting readings of the closure: the decoded path first, then the raw path with the `;parameters` of each
	/// segment cut before anything is decoded, decoded, when that is another path. A server that cuts first reads it so.
	/// The raw cut is checked the way the decoded path is: a broken escape or a NUL refuses the request. `*` has no starts.
	pub(crate) fn starts(&self) -> Result<Vec<Vec<u8>>, Refusal> {
		if self.decoded.is_empty() {
			return Ok(Vec::new());
		}
		let (cut, broken) = decode(&cut_parameters(self.raw_path.as_bytes()));
		if broken || cut.contains(&0) {
			return Err(Refusal::new("core.malformed", 400));
		}
		let mut starts = vec![self.decoded.clone()];
		if cut != self.decoded {
			starts.push(cut);
		}
		Ok(starts)
	}

	/// The readings and the forms, with the work budget the policy allows.
	pub(crate) fn judged_with(&self, budget: usize) -> Result<Judged, Refusal> {
		let readings = self.readings_with(budget)?;
		let views: Vec<Vec<u8>> = readings
			.iter()
			.map(|reading| reading.bytes.to_ascii_lowercase())
			.collect();
		let lowered = views.len();
		let forms = FormSet::of(self, &readings);
		Ok(Judged {
			readings,
			views,
			lowered,
			forms,
		})
	}

	/// Whether the path shows this form: the form holds on the target as received, or on one of its readings. See
	/// `FormSet` for the rule; a path over the bound or the budget shows no form (it is refused before a form is read).
	pub fn has(&self, form: Form) -> bool {
		self.judged()
			.is_ok_and(|judged| judged.forms.contains(form))
	}

	/// Whether a query name repeats under any of three readings of the query, with `+` as a space. A rule matches when any
	/// reading repeats a name:
	/// (a) split on `&`; the name is what stands before the first raw `=` of a pair, decoded;
	/// (b) split on `&` and `;`; the same name;
	/// (c) split on `&` and `;`; each pair is decoded whole first, and the name is what stands before its first `=`.
	/// A query with neither `;` nor `%` has the same names under all three, so it is read once, as (a).
	/// It does not read a separator written as an escape (`%3B`, `%26`), which is part of a value, nor the names a
	/// framework folds: PHP reads a dot or a space in a name as `_`, and `a[]` and `a[0]` as one slot. Here they differ.
	pub fn repeated_query(&self) -> bool {
		let Some(query) = self.query.as_deref() else {
			return false;
		};
		repeats(query.split('&'), raw_name)
			|| (query.contains([';', '%']) && repeats(query.split(['&', ';']), raw_name))
			|| (query.contains([';', '%']) && repeats(query.split(['&', ';']), whole_name))
	}
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "path_closure_tests.rs"]
mod closure_tests;
