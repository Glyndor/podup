//! Refuses two spellings that Docker Compose reads differently from their text:
//! a number with a leading zero, which Compose reads as octal, and an amount of
//! bytes written as an unquoted number that is not a whole number. Only plain
//! scalars are refused. The raw document says which values were plain, and the
//! check reads the interpolated value at the same path, so `${N}` with `0644`
//! in the environment is refused while `"0644"` stays text.

use super::scalars::{Kind, SERVICE_FIELDS};
use super::textual::TEXT_SCALARS;
use crate::error::{sanitize_name, ComposeError, Result};
use serde_yaml::document::{Document, Loader, Node};
use serde_yaml::limits::Limits;
use serde_yaml::scanner::ScalarStyle;
use serde_yaml::Value;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// How the value at a path is read.
#[derive(Clone, Copy)]
enum Check {
	/// A number: a leading zero is refused.
	Number,
	/// An amount of bytes: a leading zero and an unquoted float are refused.
	Amount,
}

/// Number fields that `SERVICE_FIELDS` does not list, relative to a service.
const NUMBER_EXTRA: &[&[&str]] = &[
	&["ports", "*"],
	&["ports", "*", "published"],
	&["cpus"],
	&["deploy", "resources", "limits", "cpus"],
	&["deploy", "resources", "reservations", "cpus"],
	&["expose", "*"],
	&["blkio_config", "device_read_bps", "*", "rate"],
	&["blkio_config", "device_write_bps", "*", "rate"],
	&["blkio_config", "device_read_iops", "*", "rate"],
	&["blkio_config", "device_write_iops", "*", "rate"],
];

/// Amount fields that `TEXT_SCALARS` does not list, relative to a service.
const AMOUNT_EXTRA: &[&[&str]] = &[
	&["build", "shm_size"],
	&["deploy", "resources", "limits", "memory"],
	&["deploy", "resources", "reservations", "memory"],
];

/// The sections whose entries are read as services or jobs.
const SECTIONS: &[&str] = &["services", "jobs"];

/// The deepest chain of aliases and merge keys that is followed.
const MAX_DEPTH: usize = 16;

/// The most mapping entries that are built while merge keys are resolved.
const MAX_MERGED_ENTRIES: usize = 1_000_000;

/// One step of a path into the document.
#[derive(Clone)]
enum Seg {
	Key(String),
	Index(usize),
}

/// A plain scalar found in the raw document, with the path it sits at.
struct Found {
	path: Vec<Seg>,
	raw: String,
	check: Check,
}

/// Refuses the first value at `services` or `jobs` that Docker Compose reads
/// differently from its text. Documents that do not parse as a whole are left
/// to the typed parse, which reports them.
pub(super) fn refuse_leading_zeros(content: &str, value: &Value) -> Result<()> {
	refuse_leading_zeros_within(content, value, MAX_MERGED_ENTRIES)
}

/// `refuse_leading_zeros` with the number of entries it may build.
fn refuse_leading_zeros_within(content: &str, value: &Value, budget: usize) -> Result<()> {
	let mut loader = Loader::new(content, Limits::default());
	let Some(document) = loader.next_document() else {
		return Ok(());
	};
	if document.error().is_some() {
		return Ok(());
	}
	let raw = Raw {
		doc: &document,
		cache: RefCell::default(),
		left: Cell::new(budget),
		over: Cell::new(false),
	};
	let within_budget = || {
		if raw.over.get() {
			Err(ComposeError::Invalid(format!(
				"the compose file merges too many entries with '<<' to check its numbers (more than {MAX_MERGED_ENTRIES}); use fewer or smaller merge keys"
			)))
		} else {
			Ok(())
		}
	};
	let Some(root) = raw.resolve(0) else {
		return Ok(());
	};
	let patterns = patterns();
	for section in SECTIONS {
		let Some(section_at) = raw.child(root, section) else {
			continue;
		};
		for (pattern, check) in &patterns {
			let full: Vec<&str> = std::iter::once("*")
				.chain(pattern.iter().copied())
				.collect();
			let mut found = Vec::new();
			let mut path = vec![Seg::Key((*section).to_string())];
			raw.collect(section_at, &full, &mut path, &mut found, *check);
			within_budget()?;
			for hit in &found {
				if let Some(message) = check_value(hit, value) {
					return Err(ComposeError::Invalid(message));
				}
			}
		}
	}
	within_budget()
}

/// The field paths, relative to a service or a job, and how each is read.
fn patterns() -> Vec<(Vec<&'static str>, Check)> {
	let mut out = Vec::new();
	for (path, kind) in SERVICE_FIELDS {
		if matches!(kind, Kind::Int | Kind::Float) {
			out.push((path.to_vec(), Check::Number));
		}
	}
	for path in NUMBER_EXTRA {
		out.push((path.to_vec(), Check::Number));
	}
	for name in TEXT_SCALARS {
		out.push((vec![*name], Check::Amount));
	}
	for path in AMOUNT_EXTRA {
		out.push((path.to_vec(), Check::Amount));
	}
	out
}

/// The message for a value at a path, when the value is refused.
fn check_value(hit: &Found, root: &Value) -> Option<String> {
	let value = lookup(root, &hit.path)?;
	// Every hit is a plain scalar in the raw document, so a text here came
	// from an unquoted spelling or from a placeholder that was plain.
	// A placeholder names the resolved number, so its text is the number's own.
	let (text, fraction): (Cow<'_, str>, bool) = match untag(value) {
		Value::String(s) => (Cow::Borrowed(s.as_str()), is_fraction(s)),
		Value::Number(n) if hit.raw.contains('$') => (Cow::Owned(n.to_string()), n.is_f64()),
		Value::Number(n) => (Cow::Borrowed(hit.raw.as_str()), n.is_f64()),
		_ => return None,
	};
	let (who, key) = subject(&hit.path);
	if let Some((decimal, octal)) = zero_spellings(&text) {
		let tail = match octal {
			Some(octal) => format!(
				"Docker Compose reads it as octal ({octal}). Write {decimal}, or {octal} if you meant octal"
			),
			None => format!("write {decimal}"),
		};
		return Some(format!("{who}: {key}: {text} starts with a zero; {tail}"));
	}
	if matches!(hit.check, Check::Amount) && fraction {
		return Some(format!(
			"{who}: {key}: {text} is not a whole number; write whole bytes, or an amount with its unit in quotes, such as \"1.5g\""
		));
	}
	None
}

/// The decimal spelling, and the octal spelling when the digits are octal and
/// the value is not zero, of a text that is a sign, a zero and more digits.
fn zero_spellings(text: &str) -> Option<(String, Option<String>)> {
	let (negative, rest) = match text.as_bytes().first()? {
		b'-' => (true, &text[1..]),
		b'+' => (false, &text[1..]),
		_ => (false, text),
	};
	let bytes = rest.as_bytes();
	if bytes.len() < 2 || bytes[0] != b'0' || !bytes.iter().all(u8::is_ascii_digit) {
		return None;
	}
	let sign = if negative { "-" } else { "" };
	let trimmed = rest.trim_start_matches('0');
	let decimal = if trimmed.is_empty() {
		"0".to_string()
	} else {
		format!("{sign}{trimmed}")
	};
	let octal = if rest.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
		i64::from_str_radix(rest, 8)
			.ok()
			.filter(|value| *value != 0)
			.map(|value| format!("{sign}{value}"))
	} else {
		None
	};
	Some((decimal, octal))
}

/// Whether a text is a decimal number written with a point, signed or not, such
/// as `1.5` or `1.0`: a number that is not written as a whole number.
fn is_fraction(text: &str) -> bool {
	let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
	match unsigned.split_once('.') {
		Some((whole, fraction)) => {
			!whole.is_empty()
				&& !fraction.is_empty()
				&& whole.bytes().all(|b| b.is_ascii_digit())
				&& fraction.bytes().all(|b| b.is_ascii_digit())
		}
		None => false,
	}
}

/// The entry and the key a path names, for the message.
fn subject(path: &[Seg]) -> (String, String) {
	let section = match path.first() {
		Some(Seg::Key(section)) => section.as_str(),
		_ => "",
	};
	let name = match path.get(1) {
		Some(Seg::Key(name)) => name.as_str(),
		_ => "",
	};
	let kind = if section == "services" {
		"service"
	} else {
		"job"
	};
	let key = path
		.iter()
		.skip(2)
		.filter_map(|seg| match seg {
			Seg::Key(key) => Some(sanitize_name(key)),
			Seg::Index(_) => None,
		})
		.collect::<Vec<_>>()
		.join(".");
	(format!("{kind} '{}'", sanitize_name(name)), key)
}

/// The value at a path of the interpolated document.
fn lookup<'v>(root: &'v Value, path: &[Seg]) -> Option<&'v Value> {
	path.iter().try_fold(root, |current, seg| {
		let current = untag(current);
		match seg {
			Seg::Key(key) => current.get(key.as_str()),
			Seg::Index(index) => current.get(*index),
		}
	})
}

fn untag(value: &Value) -> &Value {
	match value {
		Value::Tagged(tagged) => untag(&tagged.value),
		_ => value,
	}
}

/// A walk over the nodes of the raw document, following aliases and merge keys
/// the way the merged value does: local keys first, then the keys of each merged
/// mapping in order, the first one that holds a key winning.
struct Raw<'a> {
	doc: &'a Document,
	/// The merged entries already built, by mapping node and by the depth it
	/// was reached at, since the depth limit can cut a result short.
	cache: RefCell<Cache>,
	/// How many entries may still be built.
	left: Cell<usize>,
	/// Set once an entry did not fit in the budget.
	over: Cell<bool>,
}

/// Merged entries by mapping node and depth; `None` for a node that cannot be read.
type Cache = HashMap<(usize, usize), Option<Rc<Entries>>>;

/// The entries of a merged mapping, in order and by key.
#[derive(Default)]
struct Entries {
	order: Vec<(String, usize)>,
	by_key: HashMap<String, usize>,
}

impl Raw<'_> {
	fn node(&self, at: usize) -> Option<&Node> {
		self.doc.event(at).map(|(node, _)| node)
	}

	/// The node an alias names, or the node itself.
	fn resolve(&self, mut at: usize) -> Option<usize> {
		for _ in 0..MAX_DEPTH {
			match self.node(at)? {
				Node::Alias(id) => at = self.doc.target(*id)?,
				_ => return Some(at),
			}
		}
		None
	}

	/// The index just after the node that starts at `at`.
	fn end(&self, at: usize) -> Option<usize> {
		let mut depth = 0usize;
		let mut index = at;
		loop {
			match self.node(index)? {
				Node::SequenceStart { .. } | Node::MappingStart { .. } => depth += 1,
				Node::SequenceEnd | Node::MappingEnd => depth = depth.checked_sub(1)?,
				_ => {}
			}
			index += 1;
			if depth == 0 {
				return Some(index);
			}
		}
	}

	/// The entries of the mapping at `at` as they are written, with the index
	/// of each value, without the merge keys.
	fn local(&self, at: usize) -> Option<Vec<(String, usize)>> {
		let mut out = Vec::new();
		let mut index = at + 1;
		loop {
			match self.node(index)? {
				Node::MappingEnd => return Some(out),
				Node::Scalar { value, .. } => {
					let value_at = index + 1;
					out.push((value.to_string(), value_at));
					index = self.end(value_at)?;
				}
				_ => return None,
			}
		}
	}

	/// The mappings a merge key names: one mapping, or the mappings of a sequence.
	fn merge_sources(&self, at: usize) -> Vec<usize> {
		let Some(at) = self.resolve(at) else {
			return Vec::new();
		};
		match self.node(at) {
			Some(Node::MappingStart { .. }) => vec![at],
			Some(Node::SequenceStart { .. }) => {
				let mut out = Vec::new();
				let mut index = at + 1;
				while let Some(node) = self.node(index) {
					if matches!(node, Node::SequenceEnd) {
						break;
					}
					if let Some(item) = self.resolve(index) {
						out.push(item);
					}
					match self.end(index) {
						Some(next) => index = next,
						None => break,
					}
				}
				out
			}
			_ => Vec::new(),
		}
	}

	/// The entries of the mapping at `at` as the merged value has them.
	fn effective(&self, at: usize, depth: usize) -> Option<Rc<Entries>> {
		if depth > MAX_DEPTH {
			return None;
		}
		if let Some(cached) = self.cache.borrow().get(&(at, depth)) {
			return cached.clone();
		}
		if self.over.get() {
			return None;
		}
		let built = self.build(at, depth).map(Rc::new);
		if !self.over.get() {
			self.cache.borrow_mut().insert((at, depth), built.clone());
		}
		built
	}

	/// Merges the mapping at `at`, giving up when the budget runs out.
	fn build(&self, at: usize, depth: usize) -> Option<Entries> {
		let mut out = Entries::default();
		let mut merged = Vec::new();
		for (key, value) in self.local(at)? {
			if key == "<<" {
				merged.push(value);
			} else {
				self.push(&mut out, key, value)?;
			}
		}
		// A source named again adds no key, so it is read only once.
		let mut seen = HashSet::new();
		for value in merged {
			for base in self.merge_sources(value) {
				if !seen.insert(base) {
					continue;
				}
				let Some(entries) = self.effective(base, depth + 1) else {
					if self.over.get() {
						return None;
					}
					continue;
				};
				for (key, value) in &entries.order {
					if !out.by_key.contains_key(key) {
						self.push(&mut out, key.clone(), *value)?;
					}
				}
			}
		}
		Some(out)
	}

	/// Adds one entry at the cost of one from the budget. The first value of a
	/// key is the one looked up.
	fn push(&self, out: &mut Entries, key: String, value: usize) -> Option<()> {
		let Some(left) = self.left.get().checked_sub(1) else {
			self.over.set(true);
			return None;
		};
		self.left.set(left);
		out.by_key.entry(key.clone()).or_insert(value);
		out.order.push((key, value));
		Some(())
	}

	/// The index of the value under `key` in the mapping at `at`.
	fn child(&self, at: usize, key: &str) -> Option<usize> {
		let at = self.resolve(at)?;
		if !matches!(self.node(at)?, Node::MappingStart { .. }) {
			return None;
		}
		self.effective(at, 0)?.by_key.get(key).copied()
	}

	/// Records every plain scalar that the pattern reaches under `at`.
	fn collect(
		&self,
		at: usize,
		pattern: &[&str],
		path: &mut Vec<Seg>,
		found: &mut Vec<Found>,
		check: Check,
	) {
		let Some(at) = self.resolve(at) else {
			return;
		};
		let Some(node) = self.node(at) else {
			return;
		};
		let Some((head, rest)) = pattern.split_first() else {
			if let Node::Scalar {
				tag: None,
				style: ScalarStyle::Plain,
				value,
			} = node
			{
				found.push(Found {
					path: path.clone(),
					raw: value.to_string(),
					check,
				});
			}
			return;
		};
		if *head != "*" {
			if matches!(node, Node::MappingStart { .. }) {
				if let Some(value) = self.child(at, head) {
					path.push(Seg::Key((*head).to_string()));
					self.collect(value, rest, path, found, check);
					path.pop();
				}
			}
			return;
		}
		match node {
			Node::MappingStart { .. } => {
				let Some(entries) = self.effective(at, 0) else {
					return;
				};
				for (key, value) in &entries.order {
					path.push(Seg::Key(key.clone()));
					self.collect(*value, rest, path, found, check);
					path.pop();
				}
			}
			Node::SequenceStart { .. } => {
				let mut index = at + 1;
				let mut position = 0;
				while let Some(item) = self.node(index) {
					if matches!(item, Node::SequenceEnd) {
						break;
					}
					path.push(Seg::Index(position));
					self.collect(index, rest, path, found, check);
					path.pop();
					position += 1;
					match self.end(index) {
						Some(next) => index = next,
						None => break,
					}
				}
			}
			_ => {}
		}
	}
}

#[cfg(test)]
#[path = "leading_zero_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "leading_zero_more_tests.rs"]
mod more_tests;

#[cfg(test)]
#[path = "leading_zero_cost_tests.rs"]
mod cost_tests;
