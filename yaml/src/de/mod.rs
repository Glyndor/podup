//! From the events of a document to values. Follows `yaml_serde`'s `de.rs`;
//! see `yaml/LICENSE-libyaml`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects, clippy::expect_used))]

use crate::document::Loader;
use crate::error::{Error, END_OF_STREAM, MORE_THAN_ONE_DOCUMENT};
use crate::limits::{Budget, Limits};
use crate::policy::{Policy, Shipped};
use crate::reader::Reader;
use crate::value::Value;
use events::Events;
use path::Path;

pub mod count;
pub mod events;
mod node;
pub mod path;
pub mod prepass;
mod request;
pub mod text;
mod tree;
pub mod value;

/// The value of the only document of `input`, read with `limits`.
pub fn value_from_str(input: &str, limits: Limits) -> Result<Value, Error> {
	value_with::<Shipped>(input, limits)
}

/// Deserialize the only document of `input` under `limits`.
pub fn node_from_str<'de, T: serde::Deserialize<'de>>(
	input: &'de str,
	limits: Limits,
) -> Result<T, Error> {
	node_with::<Shipped, T>(input, limits)
}

pub(crate) fn node_with<'de, P: Policy, T: serde::Deserialize<'de>>(
	input: &'de str,
	limits: Limits,
) -> Result<T, Error> {
	single::<P, T>(input, limits, true, |events| {
		T::deserialize(&mut node::NodeDe::<P>::new(events))
	})
}

/// Read the only document of `input` and skip it, reading nothing of it.
///
/// Unlike `node_from_str::<IgnoredAny>`, this does not charge the expansion of
/// aliases: under `Limits::compose()` the node path refuses a document that
/// this function accepts, because the node path builds its nodes to count them.
pub fn ignored_from_str(input: &str, limits: Limits) -> Result<(), Error> {
	single::<Shipped, ()>(input, limits, false, |events| events.ignore_any())
}

pub(crate) fn value_with<P: Policy>(input: &str, limits: Limits) -> Result<Value, Error> {
	single::<P, Value>(input, limits, true, |events| {
		tree::build::<P>(events, Path::Root)
	})
}

/// Read the one document of `input` with `visit`, and refuse what the limits do
/// not allow. The loader and the pre-pass share the same limits, so a text the
/// loader reads without error is one the pre-pass accepts, apart from the size
/// rule of an alias document. That rule is run first when it can apply, and
/// otherwise the pre-pass runs only to name the refusal of a failed reading.
/// `builds` tells whether `visit` builds values, which is what the expansion
/// ceiling is about.
fn single<P: Policy, T>(
	input: &str,
	limits: Limits,
	builds: bool,
	visit: impl FnOnce(&mut Events<'_>) -> Result<T, Error>,
) -> Result<T, Error> {
	if prepass::must_run_first(input, &limits) {
		prepass::prepass(Reader::with_policy::<P>(input), input.len(), &limits)?;
		return read_one::<P, T>(input, limits, builds, visit);
	}
	match read_one::<P, T>(input, limits, builds, visit) {
		Ok(value) => Ok(value),
		Err(error) => {
			prepass::prepass(Reader::with_policy::<P>(input), input.len(), &limits)?;
			Err(error)
		}
	}
}

/// Read the one document of `input` with `visit`, count its expansion when a
/// ceiling is set and `visit` builds values, and refuse a second document after
/// the first is read.
fn read_one<P: Policy, T>(
	input: &str,
	limits: Limits,
	builds: bool,
	visit: impl FnOnce(&mut Events<'_>) -> Result<T, Error>,
) -> Result<T, Error> {
	let mut loader = Loader::with_policy::<P>(input, limits);
	let document = loader
		.next_document()
		.ok_or_else(|| Error::value(END_OF_STREAM, None))?;
	// The expansion is counted before anything is built, so a bomb is refused
	// without its nodes ever existing. The count runs when the document holds
	// an alias node, so a `*` inside a scalar is not charged. A visitor that
	// builds nothing expands nothing, so it is not charged.
	// A count that ends on another error did not cover the document: the
	// count stops where an ignored part is recursive, and the visitor may
	// still expand an alias the count never reached. So the visitor is charged
	// node by node instead, and the parts it skips are not.
	let expands = builds && (limits.expanded_nodes.is_some() || limits.expanded_bytes.is_some());
	let mut events = Events::new(&document, &limits);
	if expands && document.aliased {
		let mut budget = Budget::new(&limits);
		match count::count(&mut Events::new(&document, &limits), &mut budget) {
			Ok(()) => {}
			Err(error) if count::is_expansion_limit(&error) => return Err(error),
			Err(_) => events = events.with_budget(Budget::new(&limits)),
		}
	}
	let value = visit(&mut events)?;
	if let Some(error) = document.error() {
		return Err(error.clone());
	}
	if loader.next_document().is_some() {
		return Err(Error::value(MORE_THAN_ONE_DOCUMENT, None));
	}
	Ok(value)
}

/// The reading in the order `single` had before a failed reading moved the
/// pre-pass behind it: the pre-pass first, then the reading. The tests compare
/// the two orders.
#[cfg(test)]
fn single_pre_first<P: Policy, T>(
	input: &str,
	limits: Limits,
	visit: impl FnOnce(&mut Events<'_>) -> Result<T, Error>,
) -> Result<T, Error> {
	prepass::prepass(Reader::with_policy::<P>(input), input.len(), &limits)?;
	read_one::<P, T>(input, limits, true, visit)
}

/// The value of `input` in the order of `single_pre_first`.
#[cfg(test)]
fn value_pre_first<P: Policy>(input: &str, limits: Limits) -> Result<Value, Error> {
	single_pre_first::<P, Value>(input, limits, |events| tree::build::<P>(events, Path::Root))
}

#[cfg(test)]
#[path = "node_limits_tests.rs"]
mod node_limits_tests;
