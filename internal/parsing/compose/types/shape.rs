//! Reading a key that takes more than one shape, and the reasons a refusal of
//! one can give.
//!
//! An untagged enum copies the value before reading it, which loses the path to
//! the entry that is wrong. A [`Shape`] reads the value once, so a list index
//! or a mapping key stays in the path. Every reason is a constant that says what
//! was expected and never quotes the file.

use std::fmt;
use std::marker::PhantomData;

use indexmap::IndexMap;
use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};

pub(crate) const ENVIRONMENT: &str =
	"expected a list or a mapping of names to text, numbers or booleans";
pub(crate) const ENVIRONMENT_VALUE: &str =
	"expected a mapping of names to text, numbers or booleans";
pub(crate) const LABELS: &str = "expected a list of name=value, or a mapping of names to text";
pub(crate) const SYSCTLS: &str = "expected a list of name=value, or a mapping of names to values";
pub(crate) const DEPENDS_ON: &str =
	"expected a list of service names, or a mapping of service names to conditions";
pub(crate) const NETWORKS: &str =
	"expected a list of network names, or a mapping of network names to settings";
pub(crate) const EXTRA_HOSTS: &str =
	"expected a list of host:address, or a mapping of host names to addresses";
pub(crate) const SSH: &str = "expected a list of keys, or a mapping of names to paths";
pub(crate) const TEXT_OR_LIST: &str = "expected text or a list of text";
pub(crate) const VOLUME: &str = "expected text, or a mapping that describes a mount";
pub(crate) const BUILD: &str = "expected a path, or a mapping of build keys";
pub(crate) const RESTART: &str = "expected one of no, always, on-failure, unless-stopped";
pub(crate) const WATCH_ACTION: &str =
	"expected one of sync, rebuild, restart, sync+restart, sync+exec";
pub(crate) const MODE: &str = "invalid mode: expected an octal number such as \"0440\"";
const MODE_NOT_OCTAL: &str = "invalid mode: a digit that is not octal";
const MODE_SPELLING: &str = "invalid mode: a number whose spelling is not known; write it as a \
	quoted octal string such as \"0440\"";
pub(crate) const DEVICE_TARGET: &str = "a long-form device is missing `target`";

const PARENTHESIS: &str = "invalid command line string: unquoted parenthesis";
const SINGLE_QUOTE: &str = "invalid command line string: unterminated single quote";
const DOUBLE_QUOTE: &str = "invalid command line string: unterminated double quote";
const GROUP: &str = "invalid command line string: unterminated group";
const COMMAND_LINE: &str = "invalid command line string";

/// The constant for what [`split_words`](super::command::split_words) refused.
pub(crate) fn command_line(why: &str) -> &'static str {
	match why {
		"unquoted parenthesis" => PARENTHESIS,
		"unterminated single quote" => SINGLE_QUOTE,
		"unterminated double quote" => DOUBLE_QUOTE,
		"unterminated group" => GROUP,
		_ => COMMAND_LINE,
	}
}

/// The constant for what a `mode:` was refused for.
pub(crate) fn mode(why: &str) -> &'static str {
	if why.contains("not octal") {
		MODE_NOT_OCTAL
	} else if why.contains("spelling is not known") {
		MODE_SPELLING
	} else {
		MODE
	}
}

/// Every message a reader of this crate raises that is safe to print. The
/// literal ones repeat an `expecting` attribute or a message written elsewhere.
const REASONS: &[&str] = &[
	ENVIRONMENT,
	ENVIRONMENT_VALUE,
	LABELS,
	SYSCTLS,
	DEPENDS_ON,
	NETWORKS,
	EXTRA_HOSTS,
	SSH,
	TEXT_OR_LIST,
	VOLUME,
	BUILD,
	RESTART,
	WATCH_ACTION,
	MODE,
	MODE_NOT_OCTAL,
	MODE_SPELLING,
	DEVICE_TARGET,
	PARENTHESIS,
	SINGLE_QUOTE,
	DOUBLE_QUOTE,
	GROUP,
	COMMAND_LINE,
	"expected a path, a mapping with `path`, or a list of them",
	"expected a path, or a mapping with `path`",
	"expected a service name, or a mapping with `service`",
	"expected a name, or a mapping that names the source",
	"expected text, or a mapping with `target`",
	"expected a port number or text",
	"expected text, or a mapping with `source`",
	"expected a number, or a mapping with `soft` and `hard`",
	"expected `all`, a number, or a list of devices",
	"expected `all` or a number",
	"expected text or a number",
	"port must be a number from 1 to 65535",
	"umask must be a quoted octal string; quote the value (only integer 0 is accepted)",
	"umask must be a quoted octal string or integer 0",
	"umask must contain one to four octal digits (0 to 7); quote the value",
	"umask must contain one to four octal digits (0 to 7); quote the value; variable did not resolve",
	"map merge requires map or sequence of maps as the value",
];

/// The reason of a refusal, when its message is one of the constants above.
pub(crate) fn known_reason(error: &serde_yaml::Error) -> Option<&'static str> {
	error.custom_among(REASONS)
}

/// A key with several shapes. A shape it does not take is refused with
/// [`Shape::REASON`].
pub(crate) trait Shape<'de>: Sized {
	const REASON: &'static str;

	fn absent<E: Error>() -> Result<Self, E> {
		Err(E::custom(Self::REASON))
	}

	fn text<E: Error>(_text: String) -> Result<Self, E> {
		Err(E::custom(Self::REASON))
	}

	fn list<A: SeqAccess<'de>>(_list: A) -> Result<Self, A::Error> {
		Err(A::Error::custom(Self::REASON))
	}

	fn mapping<A: MapAccess<'de>>(_mapping: A) -> Result<Self, A::Error> {
		Err(A::Error::custom(Self::REASON))
	}
}

/// Read a [`Shape`] from whichever shape the document has.
pub(crate) fn read<'de, T: Shape<'de>, D: Deserializer<'de>>(de: D) -> Result<T, D::Error> {
	de.deserialize_any(ShapeVisitor(PhantomData))
}

/// The items of the list form, each keeping its index in the path.
pub(crate) fn items<'de, T: Deserialize<'de>, A: SeqAccess<'de>>(
	list: A,
) -> Result<Vec<T>, A::Error> {
	Vec::deserialize(SeqAccessDeserializer::new(list))
}

/// The entries of the mapping form, each keeping its key in the path.
pub(crate) fn entries<'de, T: Deserialize<'de>, A: MapAccess<'de>>(
	mapping: A,
) -> Result<IndexMap<String, T>, A::Error> {
	IndexMap::deserialize(MapAccessDeserializer::new(mapping))
}

struct ShapeVisitor<T>(PhantomData<T>);

impl<'de, T: Shape<'de>> Visitor<'de> for ShapeVisitor<T> {
	type Value = T;

	fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(T::REASON)
	}

	fn visit_bool<E: Error>(self, _: bool) -> Result<T, E> {
		Err(E::custom(T::REASON))
	}

	fn visit_i64<E: Error>(self, _: i64) -> Result<T, E> {
		Err(E::custom(T::REASON))
	}

	fn visit_u64<E: Error>(self, _: u64) -> Result<T, E> {
		Err(E::custom(T::REASON))
	}

	fn visit_f64<E: Error>(self, _: f64) -> Result<T, E> {
		Err(E::custom(T::REASON))
	}

	fn visit_unit<E: Error>(self) -> Result<T, E> {
		T::absent()
	}

	fn visit_none<E: Error>(self) -> Result<T, E> {
		T::absent()
	}

	fn visit_some<D: Deserializer<'de>>(self, de: D) -> Result<T, D::Error> {
		de.deserialize_any(self)
	}

	fn visit_str<E: Error>(self, text: &str) -> Result<T, E> {
		T::text(text.to_owned())
	}

	fn visit_string<E: Error>(self, text: String) -> Result<T, E> {
		T::text(text)
	}

	fn visit_seq<A: SeqAccess<'de>>(self, list: A) -> Result<T, A::Error> {
		T::list(list)
	}

	fn visit_map<A: MapAccess<'de>>(self, mapping: A) -> Result<T, A::Error> {
		T::mapping(mapping)
	}
}
