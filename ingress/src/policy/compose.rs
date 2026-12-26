//! From sources to a policy: the header and size of each source, what each kind may write, and the checks
//! that need every line. Rule collections are sorted by id; exceptions may precede their declarations.

use std::collections::{BTreeMap, BTreeSet};

use super::{
	line, settings, At, Clause, Deny, Draft, Forwarded, Log, LogFailure, PathTest, Policy,
	PolicyError, Proto, Source, SourceKind, TableFull, Unlisted, MAX_FILE_BYTES,
};

const MAX_SOURCE_BYTES: usize = 65_536;
const MAX_SOURCE_LINES: usize = 1024;
const MAX_FILE_LINES: usize = 3072;
const HEADER_REASON: &str = "the first line must be: podup-ingress 1";

/// The words podup alone writes, and the words a pack may write.
const GENERATED: [&str; 3] = ["listen", "upstream", "identity"];
const PACK: [&str; 5] = ["deny", "strip", "script", "set", "allow-method"];

/// Reads the sources as one policy.
pub(super) fn compose(sources: &[Source<'_>]) -> Result<Policy, PolicyError> {
	let mut draft = Draft::default();
	for source in sources {
		// The bound on the values of a set counts one source at a time.
		let sets = std::mem::take(&mut draft.sets);
		let user_sets = std::mem::take(&mut draft.user_sets);
		read(&mut draft, source)?;
		add(&mut draft.sets, sets);
		add(&mut draft.user_sets, user_sets);
	}
	let whole = At {
		source: sources.last().map_or("policy", |s| s.name).to_string(),
		line: 0,
	};
	finish(draft, &whole)
}

/// Adds the values of `earlier` sources to the sets.
fn add(sets: &mut BTreeMap<String, BTreeSet<String>>, earlier: BTreeMap<String, BTreeSet<String>>) {
	for (name, values) in earlier {
		sets.entry(name).or_default().extend(values);
	}
}

/// Reads one source into the draft.
fn read(draft: &mut Draft, source: &Source<'_>) -> Result<(), PolicyError> {
	draft.from_user = matches!(source.kind, SourceKind::User | SourceKind::File);
	let mut at = At {
		source: source.name.to_string(),
		line: 0,
	};
	let (bytes, lines) = if source.kind == SourceKind::File {
		(MAX_FILE_BYTES, MAX_FILE_LINES)
	} else {
		(MAX_SOURCE_BYTES, MAX_SOURCE_LINES)
	};
	if source.text.len() > bytes {
		return Err(at.error("the file is too large"));
	}
	let mut seen = 0usize;
	for (index, raw) in source.text.lines().enumerate() {
		let code = code_of(raw);
		let words: Vec<&str> = code.split_ascii_whitespace().collect();
		let Some(&first) = words.first() else {
			continue;
		};
		at.line = index + 1;
		seen += 1;
		if seen > lines {
			return Err(at.error("too many lines"));
		}
		if seen == 1 {
			if words.as_slice() != ["podup-ingress", "1"] {
				return Err(at.error(HEADER_REASON));
			}
			continue;
		}
		allowed(source.kind, first).map_err(|reason| at.error(reason))?;
		let before = (draft.denies.len(), draft.scripts.len());
		if !line::apply(draft, &at, &words)? && !settings::apply(draft, &at, &words)? {
			return Err(at.error("unknown directive"));
		}
		if draft.from_user {
			let fresh: Vec<String> = draft.denies[before.0..]
				.iter()
				.map(|(_, rule)| rule.id.clone())
				.chain(
					draft.scripts[before.1..]
						.iter()
						.map(|(_, rule)| rule.id.clone()),
				)
				.collect();
			draft.user_ids.extend(fresh);
		}
	}
	if seen == 0 {
		at.line = 0;
		return Err(at.error(HEADER_REASON));
	}
	Ok(())
}

/// The line without its comment: a `#` that begins a word starts the comment, one inside a word is part of a value.
fn code_of(raw: &str) -> &str {
	let bytes = raw.as_bytes();
	for (index, byte) in bytes.iter().enumerate() {
		if *byte == b'#' && (index == 0 || matches!(bytes[index - 1], b' ' | b'\t')) {
			return &raw[..index];
		}
	}
	raw
}

/// Whether a source of this kind may write a line that starts with `word`. Unknown words pass here and are
/// refused by the readers.
fn allowed(kind: SourceKind, word: &str) -> Result<(), String> {
	let generated = GENERATED.contains(&word);
	match kind {
		SourceKind::File => Ok(()),
		SourceKind::Generated if generated => Ok(()),
		SourceKind::Generated => Err("podup writes only listen, upstream and identity".to_string()),
		SourceKind::Pack | SourceKind::User if generated => {
			Err(format!("only podup may write {word}"))
		}
		SourceKind::Pack if !PACK.contains(&word) => Err(format!("a pack may not write {word}")),
		SourceKind::Pack | SourceKind::User => Ok(()),
	}
}

/// The checks that need the whole draft.
fn finish(draft: Draft, whole: &At) -> Result<Policy, PolicyError> {
	let listen = draft
		.listen
		.ok_or_else(|| whole.error("listen is missing"))?;
	let upstream = draft
		.upstream
		.ok_or_else(|| whole.error("upstream is missing"))?;
	let unlisted = draft.unlisted.unwrap_or(Unlisted::Status(421));
	if draft.hosts.is_empty() && unlisted != Unlisted::Pass {
		return Err(
			whole.error("public-host is missing; name the hosts or write: unlisted-host pass")
		);
	}
	let limits = draft
		.limits
		.resolve()
		.map_err(|reason| whole.error(reason))?;

	let mut ids = BTreeSet::new();
	let declared = draft
		.denies
		.iter()
		.map(|(at, rule)| (at, &rule.id))
		.chain(draft.strips.iter().map(|(at, rule)| (at, &rule.id)))
		.chain(draft.methods.iter().map(|(at, rule)| (at, &rule.id)))
		.chain(draft.scripts.iter().map(|(at, rule)| (at, &rule.id)));
	for (at, id) in declared {
		if !ids.insert(id.clone()) {
			return Err(at.error(format!("rule id given twice: {id}")));
		}
	}
	let mut excepted = BTreeMap::new();
	for (at, id, reason) in draft.excepts {
		if !ids.contains(&id) {
			return Err(at.error(format!("except names an unknown rule: {id}")));
		}
		if excepted.insert(id.clone(), reason).is_some() {
			return Err(at.error(format!("rule excepted twice: {id}")));
		}
	}

	// An operator's rule resolves `@name` against the operator's sets only. A pack's rule resolves it against the sets the
	// packs wrote, and an operator's set of the same name replaces that pack's values there: the operator parameterises a
	// pack's rule (the PHP pack's `set scripts` is replaced this way). A pack's set never reaches an operator's rule.
	let operator = draft.user_sets.clone();
	let mut sets = draft.sets;
	sets.extend(draft.user_sets);
	let user_ids = draft.user_ids;

	let mut denies = Vec::new();
	for (at, rule) in draft.denies {
		if excepted.contains_key(&rule.id) {
			continue;
		}
		let scope = if user_ids.contains(&rule.id) {
			&operator
		} else {
			&sets
		};
		let names: Vec<&String> = rule
			.clauses
			.iter()
			.flat_map(|clause| match clause {
				Clause::Path(_, values) => values.as_slice(),
				_ => &[],
			})
			.collect();
		refuse_unset(scope, &sets, &rule.id, names, &at)?;
		let rule = expand_rule(scope, rule, &at)?;
		denies.push(rule);
	}
	denies.sort_by(|a, b| a.id.cmp(&b.id));
	let mut strips: Vec<_> = draft
		.strips
		.into_iter()
		.map(|(_, rule)| rule)
		.filter(|rule| !excepted.contains_key(&rule.id))
		.collect();
	strips.sort_by(|a, b| a.id.cmp(&b.id));
	let mut methods: Vec<_> = draft
		.methods
		.into_iter()
		.map(|(_, rule)| rule)
		.filter(|rule| !excepted.contains_key(&rule.id))
		.collect();
	methods.sort_by(|a, b| a.id.cmp(&b.id));
	let mut scripts = Vec::new();
	for (at, mut rule) in draft.scripts {
		if excepted.contains_key(&rule.id) {
			continue;
		}
		let scope = if user_ids.contains(&rule.id) {
			&operator
		} else {
			&sets
		};
		refuse_unset(scope, &sets, &rule.id, &rule.paths, &at)?;
		rule.paths = rule.paths.iter().flat_map(|p| expand(scope, p)).collect();
		if rule.paths.iter().any(|path| !path.starts_with('/')) {
			return Err(at.error("a script path starts with /"));
		}
		scripts.push(rule);
	}
	scripts.sort_by(|a, b| a.id.cmp(&b.id));

	Ok(Policy {
		listen,
		upstream,
		identity: draft.identity.unwrap_or_else(|| "none".to_string()),
		hosts: draft.hosts,
		public_ports: {
			let mut ports = draft.public_ports;
			ports.sort_unstable();
			ports
		},
		unlisted,
		trusted: draft.trusted,
		forwarded: draft.forwarded.unwrap_or(Forwarded::Rewrite),
		proto: draft.proto.unwrap_or(Proto::Https),
		upgrades: draft.upgrades,
		denies,
		strips,
		methods,
		scripts,
		limits,
		table_full: draft.table_full.unwrap_or(TableFull::Refuse),
		log: draft.log.unwrap_or(Log::Refused),
		log_fields: draft.log_fields.unwrap_or_default(),
		log_failure: draft.log_failure.unwrap_or(LogFailure::Drop),
		excepted: excepted.into_iter().collect(),
	})
}

/// A value, or the values of the set it names; nothing for a set that was never written.
fn expand(sets: &BTreeMap<String, BTreeSet<String>>, value: &str) -> Vec<String> {
	match value.strip_prefix('@') {
		Some(name) => sets
			.get(name)
			.into_iter()
			.flat_map(|values| values.iter().cloned())
			.collect(),
		None => vec![value.to_string()],
	}
}

/// Refuses a rule that names a set nobody wrote in its scope. A set that a pack wrote, and that an operator's rule names,
/// is refused with that reason: a pack's set never reaches the operator's rules, and the policy is not served without them.
fn refuse_unset<'a>(
	scope: &BTreeMap<String, BTreeSet<String>>,
	sets: &BTreeMap<String, BTreeSet<String>>,
	id: &str,
	values: impl IntoIterator<Item = &'a String>,
	at: &At,
) -> Result<(), PolicyError> {
	let Some(name) = unset(scope, values).into_iter().next() else {
		return Ok(());
	};
	// A set that exists with no value is refused like one that was never written: a rule over it would match nothing.
	let reason = if scope.contains_key(&name) {
		format!("the rule {id} names the set {name}, which holds no value")
	} else if sets.contains_key(&name) {
		format!("the rule {id} names the set {name}, which only a pack wrote")
	} else {
		format!("the rule {id} names the set {name}, which was never written")
	};
	Err(at.error(reason))
}

/// The sets named in `values` that were never written, each once, in the order they appear.
fn unset<'a>(
	sets: &BTreeMap<String, BTreeSet<String>>,
	values: impl IntoIterator<Item = &'a String>,
) -> Vec<String> {
	let mut missing: Vec<String> = Vec::new();
	for name in values
		.into_iter()
		.filter_map(|value| value.strip_prefix('@'))
	{
		let written = sets.get(name).is_some_and(|values| !values.is_empty());
		if !written && !missing.iter().any(|seen| seen == name) {
			missing.push(name.to_string());
		}
	}
	missing
}

/// The rule with its sets written out. A value that came from a set obeys the rules of the clause it lands in.
fn expand_rule(
	sets: &BTreeMap<String, BTreeSet<String>>,
	mut rule: Deny,
	at: &At,
) -> Result<Deny, PolicyError> {
	for clause in &mut rule.clauses {
		if let Clause::Path(test, values) = clause {
			// A value that came from a set is lowered too, as the values written in the rule are (see `clause::parse`).
			*values = values
				.iter()
				.flat_map(|v| expand(sets, v))
				.map(|v| v.to_ascii_lowercase())
				.collect();
			let from_root = matches!(test, PathTest::Path | PathTest::Prefix);
			if from_root && values.iter().any(|value| !value.starts_with('/')) {
				return Err(at.error("a path value starts with /"));
			}
		}
	}
	Ok(rule)
}

#[cfg(test)]
#[path = "compose_tests.rs"]
mod tests;
