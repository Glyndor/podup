//! What one line of an egress proxy's log means, and the record written for it.
//!
//! The proxy writes one JSON object per line. Each carries `"v"`, the version
//! of that format. A line of another version is skipped and counted under that
//! version; a line whose `"v"` is not a usable version is counted apart; a line
//! of a kind not listed here is skipped and counted.

mod json;
mod proxy_errors;

use std::collections::BTreeMap;

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::engine::events::format_event_time;
use crate::error::Result;
use proxy_errors::ProxyErrors;

/// The version of the proxy's lines this reader understands.
const LINE_VERSION: u64 = 1;
/// The version of the records this command writes.
const RECORD_VERSION: u64 = 1;
/// The most bytes of one line that are kept: the bytes before its line feed,
/// a carriage return before the line feed included.
pub(super) const MAX_LINE: usize = 64 * 1024;
/// The last instant the TIME cell shows as a date. Its local year stays within
/// four digits for any offset from -12:00 to +14:00: 9999-12-31 23:59:59 UTC
/// is 253402300799, and 14 hours of headroom leave 253402250399.
const LAST_SHOWN_AS_DATE: u64 = 253_402_250_399;
/// The most bytes one text field of a record carries.
const MAX_FIELD: usize = 253;
/// The highest version a line may carry and still be named in the report. A
/// larger number, a zero, a negative number or a text is no usable version.
const MAX_VERSION: u64 = 9_999;
/// How many distinct versions of other formats the report names. The lines of
/// any further version are counted together.
const NAMED_VERSIONS: usize = 3;
/// The byte order mark some editors put at the head of a file.
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// One record. The fields are declared in the order their keys are written.
///
/// The text fields hold the value the proxy wrote, cut to a fixed length. The
/// JSON output escapes what JSON must escape; the table escapes what a terminal
/// must not show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Record {
	v: u64,
	event: &'static str,
	#[serde(skip_serializing_if = "Option::is_none")]
	time: Option<u64>,
	project: String,
	service: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	host: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	port: Option<u16>,
	#[serde(skip_serializing_if = "Option::is_none")]
	reason: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	detail: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	lines: Option<u64>,
}

impl Record {
	fn new(event: &'static str, project: &str, service: &str) -> Record {
		Record {
			v: RECORD_VERSION,
			event,
			time: None,
			project: bounded(project),
			service: bounded(service),
			host: None,
			port: None,
			reason: None,
			detail: None,
			lines: None,
		}
	}

	/// A place where the report is incomplete, and why.
	pub(super) fn gap(
		project: &str,
		service: &str,
		reason: &str,
		lines: Option<u64>,
		time: Option<u64>,
	) -> Record {
		let mut record = Record::new("egress_gap", project, service);
		record.reason = Some(bounded(reason));
		record.lines = lines;
		record.time = time;
		record
	}

	/// How many lines of one class were passed over.
	fn skipped(project: &str, service: &str, class: Class, lines: u64) -> Record {
		let mut record = Record::new("egress_skipped", project, service);
		record.reason = Some(class.reason());
		record.detail = class.detail();
		record.lines = Some(lines);
		record
	}

	/// The text a proxy wrote on its standard error.
	fn proxy_error(project: &str, service: &str, text: &str) -> Record {
		let mut record = Record::new("egress_gap", project, service);
		record.reason = Some("proxy_error".to_string());
		record.detail = Some(bounded(text));
		record
	}

	/// The notice that `--tail` left out `count` older refusals. It belongs to
	/// no service.
	pub(super) fn older_not_shown(project: &str, count: u64) -> Record {
		let mut record = Record::new("egress_gap", project, "");
		record.reason = Some("older_records_not_shown".to_string());
		record.detail = Some(format!(
			"{count} older records not shown; use --tail to change it"
		));
		record.lines = Some(count);
		record
	}

	/// The time the record carries, when it carries one.
	pub(super) fn time(&self) -> Option<u64> {
		self.time
	}

	/// Whether the record is a refusal or a connection the proxy could not
	/// make: the records `--tail` counts. Notices are not.
	pub(super) fn is_refusal(&self) -> bool {
		matches!(self.event, "egress_denied" | "egress_failed")
	}

	/// The record as one line of JSON, with the characters a terminal would act
	/// on written as escapes.
	pub(super) fn json(&self) -> Result<String> {
		json::line(self)
	}

	/// The header of the table.
	pub(super) fn table_header() -> String {
		columns([
			"TIME", "SERVICE", "EVENT", "HOST", "PORT", "REASON", "LINES", "DETAIL",
		])
	}

	/// The record as one row of the table.
	pub(super) fn row(&self) -> String {
		// Past the bound the date would be cut short in the cell, so the number
		// is shown instead; a record without a time keeps the cell blank.
		let time = self
			.time
			.map(|time| match i64::try_from(time) {
				Ok(secs) if time <= LAST_SHOWN_AS_DATE => format_event_time(secs),
				_ => time.to_string(),
			})
			.unwrap_or_default();
		let port = self.port.map(|port| port.to_string()).unwrap_or_default();
		let lines = self
			.lines
			.map(|lines| lines.to_string())
			.unwrap_or_default();
		let service = shown(&self.service);
		let host = shown(self.host.as_deref().unwrap_or_default());
		let reason = shown(self.reason.as_deref().unwrap_or_default());
		let detail = shown(self.detail.as_deref().unwrap_or_default());
		columns([
			&time, &service, self.event, &host, &port, &reason, &lines, &detail,
		])
	}
}

/// Pads the cells to fixed widths: rows arrive one at a time, so there is
/// nothing to measure. The detail is last and unbounded, so a notice is never
/// cut short.
fn columns(cells: [&str; 8]) -> String {
	// The LINES cell fits the longest count a `u64` can hold, so a count is never cut.
	const WIDTHS: [usize; 8] = [26, 24, 14, 40, 5, 23, 20, 0];
	let fitted: Vec<String> = cells
		.iter()
		.zip(WIDTHS)
		.map(|(cell, width)| crate::ui::fit_cell(cell, width))
		.collect();
	fitted.join(" ").trim_end().to_string()
}

/// The text as a record keeps it: the value the proxy wrote, cut to `MAX_FIELD`
/// bytes at a character boundary. Nothing is escaped here.
fn bounded(text: &str) -> String {
	let mut end = text.len().min(MAX_FIELD);
	while !text.is_char_boundary(end) {
		end -= 1;
	}
	text[..end].to_string()
}

/// The text as the table shows it. The table escapes the characters a terminal
/// must not receive; the two line separators, which a table row does not show
/// as they are, become `?`.
fn shown(text: &str) -> String {
	text.replace(['\u{2028}', '\u{2029}'], "?")
}

/// The kind of a line that is skipped and counted, which decides the notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Class {
	/// A line of this reader's format version with a kind it does not list.
	Kind,
	/// A line of this format version whose verdict this reader does not know: a
	/// newer proxy wrote it.
	Verdict,
	/// A line of another format version, which this reader does not know.
	Version(u64),
	/// A line of a version beyond the `NAMED_VERSIONS` the report names.
	MoreVersions,
	/// A line whose `"v"` is not a usable version.
	NoVersion,
}

impl Class {
	fn reason(self) -> String {
		match self {
			Class::Kind => "unknown_kind".to_string(),
			Class::Verdict => "unknown_verdict".to_string(),
			Class::Version(version) => format!("line_version_{version}"),
			Class::MoreVersions => "line_versions_more".to_string(),
			Class::NoVersion => "no_usable_version".to_string(),
		}
	}

	fn detail(self) -> Option<String> {
		match self {
			Class::Version(version) => Some(format!(
				"lines written in format version {version}, which this podup does not read: update podup"
			)),
			Class::MoreVersions => Some(
				"lines written in further format versions, which this podup does not read: update podup"
					.to_string(),
			),
			Class::Verdict => Some(
				"lines with a verdict this podup does not read: a newer proxy wrote them, update podup"
					.to_string(),
			),
			Class::Kind | Class::NoVersion => None,
		}
	}
}

/// What one line turned out to be.
enum Read {
	Record(Record),
	Ignored,
	/// A line that is not read, and the class it is counted under.
	Skipped(Class),
	Malformed,
}

/// The format version a line carries.
enum Version {
	Known,
	Other(u64),
	Unusable,
}

/// The top-level members of a line that is one JSON object. A key that appears
/// twice makes the line malformed, so the value of one of the two is never
/// read in its place. Values nested inside a member are not read, so a repeat
/// inside one of them is not checked.
struct Members(Map<String, Value>);

impl<'de> Deserialize<'de> for Members {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
		deserializer.deserialize_map(MembersVisitor).map(Members)
	}
}

struct MembersVisitor;

impl<'de> Visitor<'de> for MembersVisitor {
	type Value = Map<String, Value>;

	fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
		formatter.write_str("a JSON object with no repeated key")
	}

	fn visit_map<A: MapAccess<'de>>(
		self,
		mut access: A,
	) -> std::result::Result<Self::Value, A::Error> {
		let mut members = Map::new();
		while let Some((key, value)) = access.next_entry::<String, Value>()? {
			if members.contains_key(&key) {
				return Err(de::Error::custom("repeated key"));
			}
			members.insert(key, value);
		}
		Ok(members)
	}
}

fn object(line: &[u8]) -> Option<Map<String, Value>> {
	serde_json::from_slice::<Members>(line)
		.ok()
		.map(|members| members.0)
}

fn version_of(map: &Map<String, Value>) -> Version {
	match map.get("v").and_then(Value::as_u64) {
		Some(LINE_VERSION) => Version::Known,
		Some(version @ 1..=MAX_VERSION) => Version::Other(version),
		_ => Version::Unusable,
	}
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
	map.get(key).and_then(Value::as_str)
}

fn number(map: &Map<String, Value>, key: &str) -> Option<u64> {
	map.get(key).and_then(Value::as_u64)
}

/// The kind of a line of the version read; `None` for any other line.
fn known_kind(map: Option<&Map<String, Value>>) -> Option<&str> {
	map.filter(|map| number(map, "v") == Some(LINE_VERSION))
		.and_then(|map| text(map, "event"))
}

/// What is still to be decided about the beginning of a log.
#[derive(Debug, Clone, Copy)]
enum Start {
	/// No line has been read.
	Unread,
	/// The first line was a report of dropped lines, written at this time.
	AfterDropped(Option<u64>),
	/// Nothing left to decide.
	Settled,
}

fn read_line(map: Option<&Map<String, Value>>, project: &str, service: &str) -> Read {
	let Some(map) = map else {
		return Read::Malformed;
	};
	match version_of(map) {
		Version::Known => {}
		Version::Other(version) => return Read::Skipped(Class::Version(version)),
		Version::Unusable => return Read::Skipped(Class::NoVersion),
	}
	let (Some(kind), Some(time)) = (text(map, "event"), number(map, "time")) else {
		return Read::Malformed;
	};
	let event = match kind {
		"listening" | "stopped" => return Read::Ignored,
		"dropped" => {
			return match number(map, "lines") {
				Some(lines) => Read::Record(Record::gap(
					project,
					service,
					"lines_dropped",
					Some(lines),
					Some(time),
				)),
				None => Read::Malformed,
			};
		}
		"refused" => "egress_denied",
		"connect" | "http" | "forward" | "fixed" | "none" => match text(map, "verdict") {
			Some("allowed") => return Read::Ignored,
			Some("denied") => "egress_denied",
			Some("failed") => "egress_failed",
			Some(_) => return Read::Skipped(Class::Verdict),
			None => return Read::Malformed,
		},
		_ => return Read::Skipped(Class::Kind),
	};
	let Some(reason) = text(map, "reason") else {
		return Read::Malformed;
	};
	let mut record = Record::new(event, project, service);
	record.time = Some(time);
	record.reason = Some(bounded(reason));
	// A connection turned away, or closed before its request, has no destination.
	if !matches!(kind, "refused" | "none") {
		let port = number(map, "port").and_then(|port| u16::try_from(port).ok());
		let (Some(host), Some(port)) = (text(map, "host"), port) else {
			return Read::Malformed;
		};
		record.host = Some(bounded(host));
		record.port = Some(port);
	}
	Read::Record(record)
}

/// Lines of one sort that carry no record of their own.
#[derive(Debug, Default)]
struct Tally {
	seen: u64,
	reported: u64,
}

impl Tally {
	/// Counts one line; true when it has to be reported at once, which is the
	/// first one of a read that does not end.
	fn add(&mut self, live: bool) -> bool {
		self.seen = self.seen.saturating_add(1);
		let now = live && self.reported == 0;
		if now {
			self.reported = 1;
		}
		now
	}

	/// The lines counted and not yet reported.
	fn rest(&mut self) -> u64 {
		let rest = self.seen - self.reported;
		self.reported = self.seen;
		rest
	}
}

/// The log of one proxy, fed in chunks that may split a line anywhere.
pub(super) struct Lines {
	project: String,
	service: String,
	/// The read starts at the oldest line kept.
	from_start: bool,
	/// The whole log of a running proxy, which cannot be empty.
	never_empty: bool,
	/// The read does not end.
	live: bool,
	start: Start,
	buffer: Vec<u8>,
	too_long: bool,
	/// No line has ended yet, so a byte order mark at the head is still to be
	/// dropped.
	at_head: bool,
	skipped: BTreeMap<Class, Tally>,
	malformed: Tally,
	errors: ProxyErrors,
}

impl Lines {
	pub(super) fn new(
		project: &str,
		service: &str,
		from_start: bool,
		never_empty: bool,
		live: bool,
	) -> Lines {
		Lines {
			project: project.to_string(),
			service: service.to_string(),
			from_start,
			never_empty,
			live,
			start: Start::Unread,
			buffer: Vec::new(),
			too_long: false,
			at_head: true,
			skipped: BTreeMap::new(),
			malformed: Tally::default(),
			errors: ProxyErrors::default(),
		}
	}

	/// The records completed by this chunk.
	pub(super) fn push(&mut self, chunk: &[u8]) -> Vec<Record> {
		let mut out = Vec::new();
		for &byte in chunk {
			if byte == b'\n' {
				self.end_line(&mut out);
			} else if self.buffer.len() < MAX_LINE {
				self.buffer.push(byte);
			} else {
				self.too_long = true;
			}
		}
		out
	}

	/// Keeps the text of one chunk the proxy wrote on its standard error.
	pub(super) fn stderr(&mut self, chunk: &[u8]) {
		self.errors.push(chunk);
	}

	/// The records still owed once the log has ended.
	pub(super) fn finish(&mut self) -> Vec<Record> {
		let mut out = Vec::new();
		self.end_line(&mut out);
		match self.start {
			Start::Unread if self.never_empty => {
				out.push(self.gap("history_truncated", None, None));
			}
			// The line that would show the log is whole never came.
			Start::AfterDropped(time) => out.push(self.gap("history_truncated", None, time)),
			Start::Unread | Start::Settled => {}
		}
		for (class, mut tally) in std::mem::take(&mut self.skipped) {
			let rest = tally.rest();
			if rest > 0 {
				out.push(Record::skipped(&self.project, &self.service, class, rest));
			}
		}
		let malformed = self.malformed.rest();
		if malformed > 0 {
			out.push(self.gap("malformed_line", Some(malformed), None));
		}
		for text in std::mem::take(&mut self.errors).into_lines() {
			out.push(Record::proxy_error(&self.project, &self.service, &text));
		}
		out
	}

	fn gap(&self, reason: &str, lines: Option<u64>, time: Option<u64>) -> Record {
		Record::gap(&self.project, &self.service, reason, lines, time)
	}

	/// The class a skipped line is counted under. A version is named while there
	/// is room for it among `NAMED_VERSIONS`; the lines of a further version
	/// share the class `MoreVersions`.
	fn named_class(&self, class: Class) -> Class {
		let named = self
			.skipped
			.keys()
			.filter(|class| matches!(class, Class::Version(_)))
			.count();
		match class {
			Class::Version(_) if named >= NAMED_VERSIONS && !self.skipped.contains_key(&class) => {
				Class::MoreVersions
			}
			other => other,
		}
	}

	/// Reports a log whose beginning is gone. A log starts with `listening`,
	/// which one report of dropped lines may precede, so after such a report
	/// the next line decides.
	fn check_start(&mut self, map: Option<&Map<String, Value>>, out: &mut Vec<Record>) {
		let time = map.and_then(|map| number(map, "time"));
		let kind = known_kind(map);
		// A line of another version, or with no usable version, is counted as skipped.
		let other_version = map.is_some_and(|map| !matches!(version_of(map), Version::Known));
		let (next, gone) = match self.start {
			Start::Unread if !self.from_start || kind == Some("listening") => {
				(Start::Settled, None)
			}
			Start::Unread if kind == Some("dropped") => (Start::AfterDropped(time), None),
			Start::Unread if other_version => (Start::Settled, None),
			Start::Unread => (Start::Settled, Some(time)),
			Start::AfterDropped(first) => {
				(Start::Settled, (kind != Some("listening")).then_some(first))
			}
			Start::Settled => (Start::Settled, None),
		};
		self.start = next;
		if let Some(time) = gone {
			out.push(self.gap("history_truncated", None, time));
		}
	}

	fn end_line(&mut self, out: &mut Vec<Record>) {
		let mut line = std::mem::take(&mut self.buffer);
		let too_long = std::mem::take(&mut self.too_long);
		// A byte order mark at the head of the log is no part of its first line.
		if std::mem::take(&mut self.at_head) && line.starts_with(BOM) {
			line.drain(..BOM.len());
		}
		// A line of JSON whitespace only is blank, the same bytes `object` skips
		// around a value; a CRLF blank line leaves its `\r` behind.
		if !too_long && line.iter().all(|byte| matches!(byte, b' ' | b'\t' | b'\r')) {
			return;
		}
		let map = if too_long { None } else { object(&line) };
		self.check_start(map.as_ref(), out);
		match read_line(map.as_ref(), &self.project, &self.service) {
			Read::Record(record) => out.push(record),
			Read::Ignored => {}
			Read::Skipped(class) => {
				let class = self.named_class(class);
				if self.skipped.entry(class).or_default().add(self.live) {
					out.push(Record::skipped(&self.project, &self.service, class, 1));
				}
			}
			Read::Malformed => {
				if self.malformed.add(self.live) {
					out.push(self.gap("malformed_line", Some(1), None));
				}
			}
		}
	}
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "record_reporting_tests.rs"]
mod reporting_tests;

#[cfg(test)]
#[path = "record_reason_tests.rs"]
mod reason_tests;
