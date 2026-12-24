//! What one line of an egress proxy's log means, and the record written for it.
//!
//! The proxy writes one JSON object per line. Each carries `"v"`, the version
//! of that format. A line of another version, or of a kind not listed here, is
//! skipped and counted.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::engine::events::format_event_time;
use crate::error::Result;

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

/// One record. The fields are declared in the order their keys are written.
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
	lines: Option<u64>,
}

impl Record {
	fn new(event: &'static str, project: &str, service: &str) -> Record {
		Record {
			v: RECORD_VERSION,
			event,
			time: None,
			project: field(project),
			service: field(service),
			host: None,
			port: None,
			reason: None,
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
		record.reason = Some(field(reason));
		record.lines = lines;
		record.time = time;
		record
	}

	/// How many lines of an unknown version or kind were passed over.
	fn skipped(project: &str, service: &str, lines: u64) -> Record {
		let mut record = Record::new("egress_skipped", project, service);
		record.lines = Some(lines);
		record
	}

	/// The record as one line of JSON.
	pub(super) fn json(&self) -> Result<String> {
		crate::engine::to_query_json("egress record", self)
	}

	/// The header of the table.
	pub(super) fn table_header() -> String {
		columns([
			"TIME", "SERVICE", "EVENT", "HOST", "PORT", "REASON", "LINES",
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
		columns([
			&time,
			&self.service,
			self.event,
			self.host.as_deref().unwrap_or_default(),
			&port,
			self.reason.as_deref().unwrap_or_default(),
			&lines,
		])
	}
}

/// Pads the cells to fixed widths: rows arrive one at a time, so there is
/// nothing to measure.
fn columns(cells: [&str; 7]) -> String {
	const WIDTHS: [usize; 7] = [26, 24, 14, 40, 5, 18, 0];
	let fitted: Vec<String> = cells
		.iter()
		.zip(WIDTHS)
		.map(|(cell, width)| crate::ui::fit_cell(cell, width))
		.collect();
	fitted.join(" ").trim_end().to_string()
}

/// Escapes what could drive a terminal or end a line, then cuts to `MAX_FIELD`.
fn field(text: &str) -> String {
	let mut safe = crate::ui::sanitize_cell(text).replace(['\u{2028}', '\u{2029}'], "?");
	let mut end = safe.len().min(MAX_FIELD);
	while !safe.is_char_boundary(end) {
		end -= 1;
	}
	safe.truncate(end);
	safe
}

/// What one line turned out to be.
enum Read {
	Record(Record),
	Ignored,
	Unknown,
	Malformed,
}

fn object(line: &[u8]) -> Option<Map<String, Value>> {
	match serde_json::from_slice::<Value>(line) {
		Ok(Value::Object(map)) => Some(map),
		_ => None,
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
	if number(map, "v") != Some(LINE_VERSION) {
		return Read::Unknown;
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
			Some(_) => return Read::Unknown,
			None => return Read::Malformed,
		},
		_ => return Read::Unknown,
	};
	let Some(reason) = text(map, "reason") else {
		return Read::Malformed;
	};
	let mut record = Record::new(event, project, service);
	record.time = Some(time);
	record.reason = Some(field(reason));
	// A connection turned away, or closed before its request, has no destination.
	if !matches!(kind, "refused" | "none") {
		let port = number(map, "port").and_then(|port| u16::try_from(port).ok());
		let (Some(host), Some(port)) = (text(map, "host"), port) else {
			return Read::Malformed;
		};
		record.host = Some(field(host));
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
	skipped: Tally,
	malformed: Tally,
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
			skipped: Tally::default(),
			malformed: Tally::default(),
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
		let skipped = self.skipped.rest();
		if skipped > 0 {
			out.push(Record::skipped(&self.project, &self.service, skipped));
		}
		let malformed = self.malformed.rest();
		if malformed > 0 {
			out.push(self.gap("malformed_line", Some(malformed), None));
		}
		out
	}

	fn gap(&self, reason: &str, lines: Option<u64>, time: Option<u64>) -> Record {
		Record::gap(&self.project, &self.service, reason, lines, time)
	}

	/// Reports a log whose beginning is gone. A log starts with `listening`,
	/// which one report of dropped lines may precede, so after such a report
	/// the next line decides.
	fn check_start(&mut self, map: Option<&Map<String, Value>>, out: &mut Vec<Record>) {
		let time = map.and_then(|map| number(map, "time"));
		let kind = known_kind(map);
		let other_version = map.is_some_and(|map| number(map, "v") != Some(LINE_VERSION));
		let (next, gone) = match self.start {
			Start::Unread if !self.from_start || kind == Some("listening") => {
				(Start::Settled, None)
			}
			Start::Unread if kind == Some("dropped") => (Start::AfterDropped(time), None),
			// A line of another version is counted as skipped, not as a gap.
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
		let line = std::mem::take(&mut self.buffer);
		let too_long = std::mem::take(&mut self.too_long);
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
			Read::Unknown => {
				if self.skipped.add(self.live) {
					out.push(Record::skipped(&self.project, &self.service, 1));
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
