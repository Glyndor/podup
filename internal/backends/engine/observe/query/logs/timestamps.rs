//! The time libpod puts at the front of each log line, read while a log is
//! followed, so that the follow knows which lines an earlier stream printed.
//!
//! Lines are split on their newline and the time is taken off the front of
//! each one, unless the caller asked for it: the output is the same whether or
//! not the follow asked the daemon for times.

/// The most bytes of one line that are held back while its time is read. A
/// longer line is cut here: its time is read from the head, and the rest is
/// passed on as it arrives.
const MAX_LINE: usize = 64 * 1024;

/// The time of a line as the daemon wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
	/// Seconds since the Unix epoch and the nanoseconds in the second: the order
	/// of the lines.
	pub(super) instant: (i64, u32),
	/// The time as the daemon wrote it, which a `since` query takes as it is.
	pub(super) text: String,
}

/// What the rest of the line being read does with its bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Rest {
	/// The next bytes begin a line.
	#[default]
	Start,
	/// The rest of the line is printed as it comes.
	Print,
	/// The rest of the line is dropped, because an earlier stream printed it.
	Drop,
}

/// The lines of a followed log, per output channel: each complete line is
/// taken off its time, unless the time is kept, and a line before `skip_through`
/// is dropped, as is a line at it up to the number already printed there. The
/// newest line printed is remembered with its time, whichever channel it is on.
pub(super) struct Timeline {
	/// Whether the time stays on the lines, as `logs --timestamps` asks.
	keep: bool,
	/// The instant up to which the lines were printed already. A line before it
	/// is dropped, and so is a line at it while `skip_printed` allows.
	pub(super) skip_through: Option<(i64, u32)>,
	/// How many lines at exactly `skip_through` the stream about to be read sends
	/// first, all printed already. `None` drops every line at that instant.
	skip_printed: Option<usize>,
	/// How many printed lines carry the instant of `last`.
	printed_at_last: usize,
	/// The newest line printed, with its time.
	pub(super) last: Option<Stamp>,
	rest: [Rest; 2],
	pending: [Vec<u8>; 2],
}

impl Timeline {
	/// A timeline that prints every line, for a follow that has printed nothing.
	pub(super) fn new(keep: bool) -> Self {
		Self {
			keep,
			skip_through: None,
			skip_printed: None,
			printed_at_last: 0,
			last: None,
			rest: [Rest::Start; 2],
			pending: [Vec::new(), Vec::new()],
		}
	}

	/// Read the next stream from the newest line printed: its lines from that
	/// time on are sent again, and the ones printed at that time are dropped.
	pub(super) fn resume_from_last(&mut self) {
		self.skip_through = self.last.as_ref().map(|last| last.instant);
		self.skip_printed = Some(self.printed_at_last);
	}

	/// The text to print for the bytes `chunk` that channel `channel` sent in.
	/// Only whole lines come out: a line that is split across chunks waits for
	/// its end.
	pub(super) fn feed(&mut self, channel: usize, chunk: &[u8]) -> Vec<u8> {
		let mut pending = std::mem::take(&mut self.pending[channel]);
		pending.extend_from_slice(chunk);
		let mut out = Vec::new();
		while let Some(end) = pending.iter().position(|&b| b == b'\n') {
			let line: Vec<u8> = pending.drain(..=end).collect();
			self.segment(channel, &line, &mut out);
		}
		if pending.len() >= MAX_LINE {
			let head = std::mem::take(&mut pending);
			self.segment(channel, &head, &mut out);
		}
		self.pending[channel] = pending;
		out
	}

	/// The text to print for what channel `channel` still holds at the end of a
	/// stream: a last line that has no newline.
	pub(super) fn finish(&mut self, channel: usize) -> Vec<u8> {
		let mut out = Vec::new();
		let tail = std::mem::take(&mut self.pending[channel]);
		if !tail.is_empty() {
			self.segment(channel, &tail, &mut out);
		}
		self.rest[channel] = Rest::Start;
		out
	}

	/// Handle bytes that are part of a line: a whole line, or the head of one
	/// that is still going.
	fn segment(&mut self, channel: usize, bytes: &[u8], out: &mut Vec<u8>) {
		let next = match self.rest[channel] {
			Rest::Start => self.start(bytes, out),
			Rest::Print => {
				out.extend_from_slice(bytes);
				Rest::Print
			}
			Rest::Drop => Rest::Drop,
		};
		self.rest[channel] = if bytes.ends_with(b"\n") {
			Rest::Start
		} else {
			next
		};
	}

	/// Whether a line at the instant to skip is one an earlier stream printed, and
	/// spends one of the lines still to skip.
	fn skipped_at_skip(&mut self) -> bool {
		match self.skip_printed.as_mut() {
			None => true,
			Some(left) if *left > 0 => {
				*left -= 1;
				true
			}
			Some(_) => false,
		}
	}

	/// Handle the head of a line: its time is read and, unless the time is kept,
	/// taken off, or the line is dropped when an earlier stream printed it. Returns
	/// what the rest of the line does.
	fn start(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> Rest {
		let token_end = bytes
			.iter()
			.position(|&b| b == b' ' || b == b'\n')
			.unwrap_or(bytes.len());
		let token = &bytes[..token_end];
		let Some(instant) = parse_stamp(token) else {
			out.extend_from_slice(bytes);
			return Rest::Print;
		};
		if let Some(skip) = self.skip_through {
			if instant < skip || (instant == skip && self.skipped_at_skip()) {
				return Rest::Drop;
			}
		}
		// The newest line is the bound of a resumed stream, so an older line on
		// the other channel does not move it back.
		if self
			.last
			.as_ref()
			.is_none_or(|seen| instant >= seen.instant)
		{
			let same = self
				.last
				.as_ref()
				.is_some_and(|seen| seen.instant == instant);
			self.printed_at_last = if same { self.printed_at_last + 1 } else { 1 };
			self.last = Some(Stamp {
				instant,
				text: String::from_utf8_lossy(token).into_owned(),
			});
		}
		let body = if self.keep {
			bytes
		} else {
			let after = &bytes[token_end..];
			after.strip_prefix(b" ").unwrap_or(after)
		};
		out.extend_from_slice(body);
		Rest::Print
	}
}

/// Read a line time in RFC 3339 form with optional fractional seconds, such as
/// `2024-01-01T10:00:00.123456789Z` or `2024-01-01T11:00:00+01:00`. Returns the
/// instant as seconds since the epoch and nanoseconds, or `None` when the text
/// is not such a time.
pub(super) fn parse_stamp(text: &[u8]) -> Option<(i64, u32)> {
	let digits = |part: &[u8]| -> Option<i64> {
		if part.is_empty() || !part.iter().all(u8::is_ascii_digit) {
			return None;
		}
		Some(
			part.iter()
				.fold(0_i64, |n, &d| n * 10 + i64::from(d - b'0')),
		)
	};
	let separators: [(usize, u8); 5] = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
	if text.len() < 20 || separators.iter().any(|&(at, c)| text.get(at) != Some(&c)) {
		return None;
	}
	let year = digits(text.get(0..4)?)?;
	let month = digits(text.get(5..7)?)?;
	let day = digits(text.get(8..10)?)?;
	let hour = digits(text.get(11..13)?)?;
	let minute = digits(text.get(14..16)?)?;
	let second = digits(text.get(17..19)?)?;
	if !(1..=12).contains(&month)
		|| !(1..=days_in_month(year, month)).contains(&day)
		|| hour > 23
		|| minute > 59
		|| second > 60
	{
		return None;
	}
	let mut at: usize = 19;
	let mut nanos = 0;
	if text.get(at) == Some(&b'.') {
		let start = at + 1;
		let end = start
			+ text
				.get(start..)?
				.iter()
				.take_while(|b| b.is_ascii_digit())
				.count();
		let fraction = text.get(start..end)?;
		if fraction.is_empty() || fraction.len() > 9 {
			return None;
		}
		let scale = 10_i64.pow(9 - u32::try_from(fraction.len()).ok()?);
		nanos = u32::try_from(digits(fraction)? * scale).ok()?;
		at = end;
	}
	let offset = match text.get(at..)? {
		[b'Z'] => 0,
		[sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
			let hours = digits(&[*h1, *h2])?;
			let minutes = digits(&[*m1, *m2])?;
			let seconds = hours * 3600 + minutes * 60;
			if *sign == b'-' {
				-seconds
			} else {
				seconds
			}
		}
		_ => return None,
	};
	let days = days_from_civil(year, month, day);
	let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
	Some((seconds, nanos))
}

/// The number of days in `month` of `year` in the Gregorian calendar, leap years
/// included. `month` is 1 to 12.
fn days_in_month(year: i64, month: i64) -> i64 {
	match month {
		2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
		2 => 28,
		4 | 6 | 9 | 11 => 30,
		_ => 31,
	}
}

/// Days from 1970-01-01 to the given civil date in the proleptic Gregorian
/// calendar, negative before it.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
	let y = if month <= 2 { year - 1 } else { year };
	let era = y.div_euclid(400);
	let year_of_era = y - era * 400;
	let month_from_march = (month + 9) % 12;
	let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
	let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
	era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
#[path = "timestamps_tests.rs"]
mod tests;
