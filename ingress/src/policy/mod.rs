//! The policy of one filter: the types its lines become, and the draft the lines are collected into.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use podup_wire::host::{normalise_host, Host};

use crate::net::Net;

mod clause;
pub(crate) use clause::is_token;
mod compose;
mod limits;
mod line;
mod settings;

pub use limits::{Limits, Rate};

/// The most bytes of the policy file the program reads. The reader and the program share this number, so the two
/// cannot drift apart.
pub const MAX_FILE_BYTES: usize = 196_608;

/// Who wrote a source, which decides what it may write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
	/// Written by podup: the header and the three generated directives.
	Generated,
	/// A pack: rules only.
	Pack,
	/// The operator's file: everything but the generated directives.
	User,
	/// The one file the program reads: everything. It is the operator's own file, and every directive in it is obeyed,
	/// `upstream`, `except` and `unlisted-host pass` among them. A pack's rules reach the program only inside this file,
	/// written into it by whoever composes the policy; a pack keeps its own source kind, `Pack`, while it is composed.
	File,
}

/// One text to read, with the name errors are reported under.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
	/// The name in error messages.
	pub name: &'a str,
	/// The text of the source.
	pub text: &'a str,
	/// Who wrote it.
	pub kind: SourceKind,
}

/// Why a policy was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyError {
	/// The name of the source.
	pub source: String,
	/// The 1-based line, or 0 when the problem is the policy as a whole.
	pub line: usize,
	/// A short English reason.
	pub reason: String,
}

impl fmt::Display for PolicyError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		if self.line == 0 {
			write!(f, "{}: {}", self.source, self.reason)
		} else {
			write!(f, "{}: line {}: {}", self.source, self.line, self.reason)
		}
	}
}

impl std::error::Error for PolicyError {}

/// The scheme written into `X-Forwarded-Proto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proto {
	/// `http`.
	Http,
	/// `https`.
	Https,
}

/// What happens to the forwarded headers of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forwarded {
	/// Strip what an untrusted peer sent and write the filter's own.
	Rewrite,
	/// Pass them on unchanged and add nothing.
	Keep,
}

/// What a request for a host that is not listed gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlisted {
	/// This status.
	Status(u16),
	/// It passes: hosts are not checked.
	Pass,
}

/// One `upgrade allow` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upgrade {
	/// The protocols allowed, lowercased; `None` is any, except `h2c`, which has to be named.
	pub protocols: Option<Vec<String>>,
	/// The path prefixes; empty is every path.
	pub prefixes: Vec<String>,
}

/// Which requests are logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Log {
	/// Nothing.
	Off,
	/// Refusals.
	Refused,
	/// Every request.
	All,
}

/// What happens when a log line cannot be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFailure {
	/// The line is dropped and counted.
	Drop,
	/// No request is admitted until a line can be written. The promise holds while the filter has a line to write; with
	/// `log refused` a request that is admitted is not written, so a broken output is noticed at the next refusal.
	Stop,
}

/// What a new client gets when no entry of the client table can be reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableFull {
	/// It is refused.
	Refuse,
	/// It is admitted without being tracked.
	Allow,
}

/// The request fields a log line carries besides the fixed ones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogFields {
	/// The client address.
	pub client: bool,
	/// The method.
	pub method: bool,
	/// The host.
	pub host: bool,
	/// The path, without the query.
	pub path: bool,
}

/// A shape of path that two programs may read differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
	/// `//`.
	DoubleSlash,
	/// A `.` or `..` segment.
	DotSegment,
	/// `%2f` or `%5c`.
	EncodedSeparator,
	/// An encoded `%` followed by two hex digits.
	DoubleEncoding,
	/// An encoded control byte.
	EncodedControl,
	/// A segment whose name ends with a dot or a space.
	TrailingDotSpace,
	/// A decoded path that is not valid UTF-8. Every overlong encoding is one of these.
	InvalidUtf8,
}

/// How a path clause compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathTest {
	/// The whole path.
	Path,
	/// Its start.
	Prefix,
	/// Its end.
	Suffix,
	/// Any segment.
	Segment,
	/// The start of any segment.
	SegmentPrefix,
	/// The end of any segment.
	SegmentSuffix,
	/// Anywhere inside any segment.
	SegmentContains,
	/// The last segment.
	Last,
}

/// One condition of a `deny` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clause {
	/// A header is present, or present with a value.
	Header {
		/// The name, lowercased.
		name: String,
		/// The value, when the clause names one.
		value: Option<String>,
	},
	/// The method is one of these.
	Method(Vec<String>),
	/// The path meets one of these values.
	Path(PathTest, Vec<String>),
	/// The path has this shape.
	Form(Form),
	/// The body is chunked.
	Chunked,
	/// A query name appears twice.
	RepeatedQuery,
	/// The request asks for a protocol upgrade.
	Upgrade,
}

/// A rule that refuses a request when all its clauses match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deny {
	/// The id of the rule.
	pub id: String,
	/// The clauses.
	pub clauses: Vec<Clause>,
}

/// A rule that removes headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strip {
	/// The id of the rule.
	pub id: String,
	/// The header names, lowercased.
	pub headers: Vec<String>,
}

/// A rule that refuses every script path it does not list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
	/// The id of the rule.
	pub id: String,
	/// The suffixes that make a path a script, lowercased.
	pub suffixes: Vec<String>,
	/// The paths allowed.
	pub paths: Vec<String>,
}

/// A rule that refuses every method it does not list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowMethod {
	/// The id of the rule.
	pub id: String,
	/// The methods it lets through.
	pub methods: Vec<String>,
}

/// The most `public-port` lines a policy may hold.
pub const MAX_PUBLIC_PORTS: usize = 32;

/// A policy that was read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
	/// The port the filter listens on.
	pub listen: u16,
	/// Where requests go.
	pub upstream: (Host, u16),
	/// The text log lines carry to name this policy.
	pub identity: String,
	/// The public hosts.
	pub hosts: Vec<Host>,
	/// The ports by which clients reach the filter, sorted and once each. A request whose `Host` names a public host and one
	/// of these ports keeps the port upstream, unless it is the default of the announced scheme.
	pub public_ports: Vec<u16>,
	/// What an unlisted host gets.
	pub unlisted: Unlisted,
	/// The proxies whose forwarded headers are believed.
	pub trusted: Vec<Net>,
	/// What happens to forwarded headers.
	pub forwarded: Forwarded,
	/// The scheme written for the upstream.
	pub proto: Proto,
	/// The upgrades allowed.
	pub upgrades: Vec<Upgrade>,
	/// The rules that refuse, sorted by id.
	pub denies: Vec<Deny>,
	/// The rules that remove headers, sorted by id.
	pub strips: Vec<Strip>,
	/// The method rules, sorted by id. Each one applies on its own.
	pub methods: Vec<AllowMethod>,
	/// The script rules, sorted by id. Each one applies on its own.
	pub scripts: Vec<Script>,
	/// The limits.
	pub limits: Limits,
	/// What a full client table does.
	pub table_full: TableFull,
	/// Which requests are logged.
	pub log: Log,
	/// The extra fields of a log line.
	pub log_fields: LogFields,
	/// What a failed log write does.
	pub log_failure: LogFailure,
	/// The excepted rules with their reasons, sorted by id.
	pub excepted: Vec<(String, String)>,
}

impl Policy {
	/// Reads the sources as one policy.
	///
	/// # Errors
	///
	/// The first line or missing piece that makes the policy unusable.
	pub fn compose(sources: &[Source<'_>]) -> Result<Policy, PolicyError> {
		compose::compose(sources)
	}
}

/// Where a line came from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct At {
	source: String,
	line: usize,
}

impl At {
	fn error(&self, reason: impl Into<String>) -> PolicyError {
		PolicyError {
			source: self.source.clone(),
			line: self.line,
			reason: reason.into(),
		}
	}
}

/// The lines collected so far, before the policy is checked as a whole.
#[derive(Debug, Default)]
struct Draft {
	listen: Option<u16>,
	upstream: Option<(Host, u16)>,
	identity: Option<String>,
	denies: Vec<(At, Deny)>,
	strips: Vec<(At, Strip)>,
	methods: Vec<(At, AllowMethod)>,
	scripts: Vec<(At, Script)>,
	/// The sets of every source but the operator's.
	sets: BTreeMap<String, BTreeSet<String>>,
	/// The operator's sets: one of these replaces the set of the same name above.
	user_sets: BTreeMap<String, BTreeSet<String>>,
	/// The rules declared by the operator's sources: they resolve their sets against the operator's sets only.
	user_ids: BTreeSet<String>,
	/// Whether the source being read is the operator's: the file the program reads, or a user source. The file of
	/// the operator is the operator's bucket, so its sets replace those of the packs.
	from_user: bool,
	excepts: Vec<(At, String, String)>,
	hosts: Vec<Host>,
	public_ports: Vec<u16>,
	unlisted: Option<Unlisted>,
	trusted: Vec<Net>,
	forwarded: Option<Forwarded>,
	proto: Option<Proto>,
	upgrades: Vec<Upgrade>,
	limits: limits::Given,
	table_full: Option<TableFull>,
	log: Option<Log>,
	log_fields: Option<LogFields>,
	log_failure: Option<LogFailure>,
}
