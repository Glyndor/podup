use super::*;

/// Every record of a whole log, as JSON.
pub(super) fn read(from_start: bool, log: &str) -> Vec<String> {
	let mut lines = Lines::new("demo", "web", from_start, false, false);
	let mut records = lines.push(log.as_bytes());
	records.extend(lines.finish());
	records
		.iter()
		.map(|record| record.json().unwrap())
		.collect()
}

pub(super) const DENIED: &str = r#"{"v":1,"time":1766000000,"event":"connect","client":"10.89.0.5","host":"api.example.com","port":443,"verdict":"denied","reason":"rule","up":0,"down":0,"secs":0}
"#;
pub(super) const DENIED_OUT: &str = r#"{"v":1,"event":"egress_denied","time":1766000000,"project":"demo","service":"web","host":"api.example.com","port":443,"reason":"rule"}"#;
pub(super) const LISTENING: &str = r#"{"v":1,"time":1,"event":"listening","doors":2}
"#;

#[test]
fn a_refusal_by_rule_is_egress_denied() {
	assert_eq!(read(false, DENIED), [DENIED_OUT]);
}

#[test]
fn a_connect_that_fails_is_egress_failed() {
	let log = r#"{"v":1,"time":2,"event":"forward","host":"db.example.org","port":5432,"verdict":"failed","reason":"connect_timeout"}
"#;
	assert_eq!(
		read(false, log),
		[
			r#"{"v":1,"event":"egress_failed","time":2,"project":"demo","service":"web","host":"db.example.org","port":5432,"reason":"connect_timeout"}"#
		]
	);
}

#[test]
fn start_stop_and_allowed_lines_give_no_record() {
	let log = r#"{"v":1,"time":1,"event":"listening","doors":2}
{"v":1,"time":2,"event":"connect","host":"a","port":1,"verdict":"allowed","reason":"closed"}
{"v":1,"time":3,"event":"stopped","open":0}
"#;
	assert!(read(true, log).is_empty());
}

#[test]
fn a_refused_fixed_forward_is_egress_denied() {
	let log = r#"{"v":1,"time":2,"event":"fixed","client":"10.89.0.5","host":"db.internal","port":5432,"verdict":"denied","reason":"private"}
"#;
	assert_eq!(
		read(false, log),
		[
			r#"{"v":1,"event":"egress_denied","time":2,"project":"demo","service":"web","host":"db.internal","port":5432,"reason":"private"}"#
		]
	);
}

#[test]
fn a_connection_turned_away_is_egress_denied_with_no_destination() {
	let log = r#"{"v":1,"time":2,"event":"refused","client":"10.0.0.5","reason":"busy"}
"#;
	assert_eq!(
		read(false, log),
		[
			r#"{"v":1,"event":"egress_denied","time":2,"project":"demo","service":"web","reason":"busy"}"#
		]
	);
}

#[test]
fn a_connection_with_no_request_is_egress_failed_with_no_destination() {
	let log = r#"{"v":1,"time":3,"event":"none","host":"","port":0,"verdict":"failed","reason":"closed"}
"#;
	assert_eq!(
		read(false, log),
		[
			r#"{"v":1,"event":"egress_failed","time":3,"project":"demo","service":"web","reason":"closed"}"#
		]
	);
}

#[test]
fn a_dropped_report_is_a_gap_with_its_count() {
	let log = r#"{"v":1,"time":3,"event":"dropped","lines":7}
"#;
	assert_eq!(
		read(false, log),
		[
			r#"{"v":1,"event":"egress_gap","time":3,"project":"demo","service":"web","reason":"lines_dropped","lines":7}"#
		]
	);
}

const UNKNOWN: &str = r#"{"v":2,"time":1,"event":"connect"}
{"time":1,"event":"connect"}
{"v":1,"time":1,"event":"tunnel"}
{"v":1,"time":1,"event":"connect","verdict":"maybe"}
"#;

#[test]
fn unknown_versions_and_kinds_are_counted_once() {
	assert_eq!(
		read(false, UNKNOWN),
		[
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"unknown_kind","lines":1}"#,
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"unknown_verdict","detail":"lines with a verdict this podup does not read: a newer proxy wrote them, update podup","lines":1}"#,
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"line_version_2","detail":"lines written in format version 2, which this podup does not read: update podup","lines":1}"#,
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"no_usable_version","lines":1}"#,
		]
	);
}

#[test]
fn a_live_read_reports_the_first_skipped_line_of_each_class_at_once() {
	let mut lines = Lines::new("demo", "web", false, false, true);
	let first = lines.push(UNKNOWN.as_bytes());
	assert_eq!(first.len(), 4, "one per class");
	assert!(first
		.iter()
		.all(|record| record.json().unwrap().ends_with(r#""lines":1}"#)));
	let rest = lines.finish();
	assert!(rest.is_empty(), "every line was one of the four first ones");
}

#[test]
fn malformed_lines_are_one_gap_with_a_total() {
	let log = r#"not json
[]
{"v":1,"time":1}
{"v":1,"time":1,"event":"connect","host":"a","verdict":"denied","reason":"rule"}
"#;
	assert_eq!(
		read(false, log),
		[
			r#"{"v":1,"event":"egress_gap","project":"demo","service":"web","reason":"malformed_line","lines":4}"#
		]
	);
}

#[test]
fn nothing_the_record_does_not_name_is_copied() {
	let log = r#"{"v":1,"time":1,"event":"http","client":"10.89.0.5","service":"db","host":"a.example","port":80,"verdict":"denied","reason":"rule","path":"/s3cret","cookie":"s3cret","body":"s3cret","address":"10.1.1.1"}
"#;
	let out = read(false, log).concat();
	assert!(out.contains(r#""service":"web""#), "{out}");
	assert!(!out.contains("s3cret") && !out.contains("10.89") && !out.contains("10.1.1.1"));
}

#[test]
fn a_hostile_host_is_escaped_in_both_forms() {
	let log = r#"{"v":1,"time":1,"event":"connect","host":"a\u0007b","port":1,"verdict":"denied","reason":"rule"}
"#;
	let mut lines = Lines::new("demo", "web", false, false, false);
	let records = lines.push(log.as_bytes());
	let json = records[0].json().unwrap();
	// The JSON carries the value the proxy wrote: the BEL is a control character,
	// which JSON escapes as the value's own six-character escape.
	assert!(json.contains(r#""host":"a\u0007b""#), "{json}");
	assert!(records[0].row().contains(r"a\u{7}b"));
	assert!(!json.contains('\u{7}') && !records[0].row().contains('\u{7}'));
}

#[test]
fn a_long_host_is_cut_to_the_bound() {
	let log = format!(
        "{{\"v\":1,\"time\":1,\"event\":\"connect\",\"host\":\"{}\",\"port\":1,\"verdict\":\"denied\",\"reason\":\"rule\"}}\n",
        "a".repeat(300)
    );
	let out = read(false, &log).concat();
	assert!(out.contains(&format!(r#""host":"{}""#, "a".repeat(253))));
}

#[test]
fn a_line_over_the_bound_is_malformed_and_the_next_one_is_read() {
	let log = format!("{}\n{DENIED}", "x".repeat(MAX_LINE + 1));
	let out = read(false, &log);
	assert_eq!(out.len(), 2);
	assert_eq!(out[0], DENIED_OUT);
	assert!(out[1].contains(r#""reason":"malformed_line","lines":1"#));
}

#[test]
fn a_line_split_between_chunks_is_one_record() {
	let mut lines = Lines::new("demo", "web", false, false, false);
	let (head, tail) = DENIED.as_bytes().split_at(20);
	assert!(lines.push(head).is_empty());
	assert_eq!(lines.push(tail).len(), 1);
	assert!(lines.finish().is_empty());
}

#[test]
fn a_log_that_does_not_start_at_the_start_says_so() {
	let out = read(true, DENIED);
	assert_eq!(
		out,
		[
			r#"{"v":1,"event":"egress_gap","time":1766000000,"project":"demo","service":"web","reason":"history_truncated"}"#,
			DENIED_OUT,
		]
	);
	assert_eq!(read(true, &format!("{LISTENING}{DENIED}")), [DENIED_OUT]);
}

const DROPPED: &str = r#"{"v":1,"time":3,"event":"dropped","lines":7}
"#;
const DROPPED_OUT: &str = r#"{"v":1,"event":"egress_gap","time":3,"project":"demo","service":"web","reason":"lines_dropped","lines":7}"#;
const TRUNCATED_AT_3: &str = r#"{"v":1,"event":"egress_gap","time":3,"project":"demo","service":"web","reason":"history_truncated"}"#;

#[test]
fn a_dropped_report_ahead_of_listening_is_not_a_truncated_log() {
	assert_eq!(
		read(true, &format!("{DROPPED}{LISTENING}{DENIED}")),
		[DROPPED_OUT, DENIED_OUT]
	);
	let mut lines = Lines::new("demo", "web", true, true, false);
	assert_eq!(lines.push(DROPPED.as_bytes()).len(), 1);
	assert!(lines.push(LISTENING.as_bytes()).is_empty());
	assert!(lines.finish().is_empty());
}

#[test]
fn a_dropped_report_followed_by_another_line_is_a_truncated_log() {
	assert_eq!(
		read(true, &format!("{DROPPED}{DENIED}")),
		[DROPPED_OUT, TRUNCATED_AT_3, DENIED_OUT]
	);
}

#[test]
fn a_dropped_report_alone_is_a_truncated_log() {
	assert_eq!(read(true, DROPPED), [DROPPED_OUT, TRUNCATED_AT_3]);
}

#[test]
fn an_empty_log_of_a_running_proxy_is_a_gap() {
	let gap = Lines::new("demo", "web", true, true, false).finish();
	assert_eq!(gap.len(), 1);
	assert!(gap[0].json().unwrap().contains("history_truncated"));
	assert!(Lines::new("demo", "web", true, false, false)
		.finish()
		.is_empty());
}

#[test]
fn the_table_has_fixed_columns() {
	assert_eq!(
		Record::table_header(),
		format!(
			"{:<26} {:<24} {:<14} {:<40} {:<5} {:<23} {:<20} DETAIL",
			"TIME", "SERVICE", "EVENT", "HOST", "PORT", "REASON", "LINES"
		)
	);
	let mut lines = Lines::new("demo", "web", false, false, false);
	let records = lines.push(DENIED.as_bytes());
	assert_eq!(
		records[0].row(),
		format!(
			"{:<26} {:<24} {:<14} {:<40} {:<5} rule",
			format_event_time(1_766_000_000),
			"web",
			"egress_denied",
			"api.example.com",
			443
		)
	);
}

/// A valid record line with spaces before its closing brace, so it is `len`
/// bytes long. JSON allows whitespace there.
fn padded(len: usize) -> String {
	let base = r#"{"v":1,"time":5,"event":"connect","host":"a","port":1,"verdict":"denied","reason":"rule""#;
	format!("{base}{}}}", " ".repeat(len - base.len() - 1))
}

#[test]
fn a_line_of_exactly_the_bound_is_read_and_one_byte_more_is_malformed() {
	let kept = read(false, &format!("{}\n", padded(MAX_LINE)));
	assert_eq!(
		kept,
		[
			r#"{"v":1,"event":"egress_denied","time":5,"project":"demo","service":"web","host":"a","port":1,"reason":"rule"}"#
		]
	);
	let over = read(false, &format!("{}\n", padded(MAX_LINE + 1)));
	assert_eq!(
		over,
		[
			r#"{"v":1,"event":"egress_gap","project":"demo","service":"web","reason":"malformed_line","lines":1}"#
		]
	);
}

#[test]
fn a_line_over_the_bound_does_not_stop_the_reader_at_the_next_line() {
	let log = format!("{}\n{}\n", padded(MAX_LINE + 1), padded(MAX_LINE));
	let out = read(false, &log);
	let gap = r#"{"v":1,"event":"egress_gap","project":"demo","service":"web","reason":"malformed_line","lines":1}"#;
	let record = r#"{"v":1,"event":"egress_denied","time":5,"project":"demo","service":"web","host":"a","port":1,"reason":"rule"}"#;
	// The record of the second line is emitted as the chunk is read; the gap
	// for the first is only owed once the read ends, so it comes last.
	assert_eq!(out, [record, gap]);
}

#[test]
fn blank_lines_are_skipped_whether_they_end_in_crlf_or_hold_only_spaces() {
	let listening = LISTENING.trim_end();
	let denied = DENIED.trim_end();
	let crlf = format!("{listening}\r\n\r\n{denied}\r\n");
	assert_eq!(read(false, &crlf), [DENIED_OUT]);
	let spaces = format!("{listening}\n   \n\t\n{denied}\n");
	assert_eq!(read(false, &spaces), [DENIED_OUT]);
}

#[test]
fn a_record_line_ending_in_crlf_is_read_as_a_record() {
	let log = DENIED.replace('\n', "\r\n");
	assert_eq!(read(false, &log), [DENIED_OUT]);
}

#[test]
fn a_time_at_the_top_of_the_range_keeps_its_number_and_never_a_wrong_date() {
	for time in [
		i64::MAX as u64,
		u64::MAX,
		253_402_300_800,
		253_402_250_400,
		253_402_250_399,
		0,
	] {
		let log = format!(
			"{{\"v\":1,\"time\":{time},\"event\":\"connect\",\"host\":\"a\",\"port\":1,\"verdict\":\"denied\",\"reason\":\"rule\"}}\n"
		);
		let mut lines = Lines::new("demo", "web", false, false, false);
		let records = lines.push(log.as_bytes());
		assert_eq!(records.len(), 1, "time {time}");
		let json = records[0].json().unwrap();
		assert!(
			json.contains(&format!(r#""time":{time},"project""#)),
			"{json}"
		);
		// Up to the last shown instant the cell is the date; past it, the number.
		let shown = if time <= LAST_SHOWN_AS_DATE {
			format_event_time(time as i64)
		} else {
			time.to_string()
		};
		let row = records[0].row();
		assert!(
			row.starts_with(&format!("{shown:<26} ")),
			"time {time}: {row}"
		);
	}
}

#[test]
fn a_carriage_return_counts_toward_the_line_bound() {
	let fits = format!("{}\r\n", padded(MAX_LINE - 1));
	assert_eq!(read(false, &fits).len(), 1);
	assert_eq!(
		read(false, &fits)[0],
		read(false, &format!("{}\n", padded(MAX_LINE - 1)))[0]
	);
	let over = format!("{}\r\n", padded(MAX_LINE));
	assert_eq!(
		read(false, &over),
		[
			r#"{"v":1,"event":"egress_gap","project":"demo","service":"web","reason":"malformed_line","lines":1}"#
		]
	);
}

pub(super) const MALFORMED_ONE: &str = r#"{"v":1,"event":"egress_gap","project":"demo","service":"web","reason":"malformed_line","lines":1}"#;

fn host_line(host: &str) -> String {
	format!(
        "{{\"v\":1,\"time\":1,\"event\":\"connect\",\"host\":\"{host}\",\"port\":1,\"verdict\":\"denied\",\"reason\":\"rule\"}}\n"
    )
}

/// The host of the one record a line gives, as the JSON output carries it.
fn kept_host(host: &str) -> String {
	let json = read(false, &host_line(host)).concat();
	let value: Value = serde_json::from_str(&json).unwrap();
	value["host"].as_str().unwrap().to_string()
}

#[test]
fn a_last_line_with_no_line_feed_is_still_one_record() {
	assert_eq!(read(false, DENIED.trim_end()), [DENIED_OUT]);
}

#[test]
fn a_host_cut_inside_a_multibyte_character_keeps_only_whole_characters() {
	// The euro sign is three bytes. Here it starts at byte 252, so the cut at
	// 253 falls after its first byte: the 252 letters are kept.
	let after_first = format!("{}€", "a".repeat(252));
	assert_eq!(after_first.len(), 255);
	assert_eq!(kept_host(&after_first), "a".repeat(252));
	// Here it starts at byte 251, so the cut falls after its second byte: the
	// 251 letters are kept and the character goes.
	let after_second = format!("{}€a", "a".repeat(251));
	assert_eq!(after_second.len(), 255);
	assert_eq!(kept_host(&after_second), "a".repeat(251));
}

#[test]
fn a_first_line_of_another_version_from_the_start_is_one_skipped_count() {
	let log = r#"{"v":2,"time":1,"event":"connect"}
"#;
	assert_eq!(
		read(true, log),
		[
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"line_version_2","detail":"lines written in format version 2, which this podup does not read: update podup","lines":1}"#
		]
	);
}

#[test]
fn a_blank_line_before_listening_does_not_make_the_start_look_cut() {
	let log = format!("\n{LISTENING}{DENIED}");
	assert_eq!(read(true, &log), [DENIED_OUT]);
}

fn connect_with_port(port: &str) -> Vec<String> {
	let log = format!(
        "{{\"v\":1,\"time\":2,\"event\":\"connect\",\"host\":\"a\",\"port\":{port},\"verdict\":\"denied\",\"reason\":\"rule\"}}\n"
    );
	read(false, &log)
}

#[test]
fn a_port_past_u16_negative_or_a_string_is_a_malformed_gap_never_a_record() {
	for port in ["70000", "-1", "\"443\""] {
		assert_eq!(connect_with_port(port), [MALFORMED_ONE], "port {port}");
	}
}

#[test]
fn a_port_of_65535_or_0_is_kept_as_the_line_wrote_it() {
	assert_eq!(
		connect_with_port("65535"),
		[
			r#"{"v":1,"event":"egress_denied","time":2,"project":"demo","service":"web","host":"a","port":65535,"reason":"rule"}"#
		]
	);
	assert_eq!(
		connect_with_port("0"),
		[
			r#"{"v":1,"event":"egress_denied","time":2,"project":"demo","service":"web","host":"a","port":0,"reason":"rule"}"#
		]
	);
}

#[test]
fn a_dropped_line_without_a_count_is_a_malformed_gap_not_an_invented_count() {
	assert_eq!(
		read(false, "{\"v\":1,\"time\":3,\"event\":\"dropped\"}\n"),
		[MALFORMED_ONE]
	);
}

#[test]
fn a_line_separator_in_a_reason_gives_valid_json_and_a_whole_table_row() {
	let log = r#"{"v":1,"time":2,"event":"connect","host":"a","port":1,"verdict":"denied","reason":"a\u2028b\u2029c"}
"#;
	let mut lines = Lines::new("demo", "web", false, false, false);
	let records = lines.push(log.as_bytes());
	let json = records[0].json().unwrap();
	let value: Value = serde_json::from_str(&json).unwrap();
	// The value is kept; the JSON writes the separators as escapes, so the
	// record stays on one line.
	assert_eq!(value["reason"], "a\u{2028}b\u{2029}c", "{json}");
	assert!(json.contains(r"a\u2028b\u2029c"), "{json}");
	assert!(!json.contains('\u{2028}') && !json.contains('\u{2029}'));
	let row = records[0].row();
	assert!(
		!row.contains('\u{2028}') && !row.contains('\u{2029}'),
		"{row}"
	);
	assert!(row.ends_with("a?b?c"), "{row}");
}

#[test]
fn a_connection_line_without_a_time_is_a_malformed_gap() {
	let log = r#"{"v":1,"event":"connect","host":"a","port":1,"verdict":"denied","reason":"rule"}
"#;
	assert_eq!(read(false, log), [MALFORMED_ONE]);
}

#[test]
fn a_connection_line_missing_a_field_or_with_a_bad_time_is_one_malformed_gap() {
	for line in [
		r#"{"v":1,"time":1,"event":"connect","host":"a","port":1,"reason":"rule"}"#,
		r#"{"v":1,"time":1,"event":"connect","host":"a","port":1,"verdict":"denied"}"#,
		r#"{"v":1,"time":1,"event":"connect","port":1,"verdict":"denied","reason":"rule"}"#,
		r#"{"v":1,"time":-1,"event":"connect","host":"a","port":1,"verdict":"denied","reason":"rule"}"#,
		r#"{"v":1,"time":1.5,"event":"connect","host":"a","port":1,"verdict":"denied","reason":"rule"}"#,
	] {
		assert_eq!(read(false, &format!("{line}\n")), [MALFORMED_ONE], "{line}");
	}
}

#[test]
fn a_live_read_reports_the_first_malformed_line_at_once() {
	let mut lines = Lines::new("demo", "web", false, false, true);
	let first: Vec<String> = lines
		.push(b"not json\n")
		.iter()
		.map(|r| r.json().unwrap())
		.collect();
	assert_eq!(first, [MALFORMED_ONE]);
	let next: Vec<String> = lines
		.push(DENIED.as_bytes())
		.iter()
		.map(|r| r.json().unwrap())
		.collect();
	assert_eq!(next, [DENIED_OUT]);
	assert!(lines.finish().is_empty());
}

#[test]
fn a_line_that_is_not_utf8_is_one_malformed_gap_and_the_next_line_is_read() {
	let mut bytes = b"{\"v\":1,\"time\":1,\"event\":\"connect\",\"host\":\"\xff\",\"port\":1,\"verdict\":\"denied\",\"reason\":\"rule\"}\n".to_vec();
	bytes.extend_from_slice(DENIED.as_bytes());
	let mut lines = Lines::new("demo", "web", false, false, false);
	let mut records = lines.push(&bytes);
	records.extend(lines.finish());
	let json: Vec<String> = records.iter().map(|r| r.json().unwrap()).collect();
	assert_eq!(json, [DENIED_OUT, MALFORMED_ONE]);
}

#[test]
fn skipped_lines_are_summarised_before_the_malformed_line_count() {
	let log = format!("{DENIED}{{\"v\":1,\"time\":1,\"event\":\"tunnel\"}}\nnot json\n");
	assert_eq!(
		read(false, &log),
		[
			DENIED_OUT,
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"unknown_kind","lines":1}"#,
			MALFORMED_ONE
		]
	);
}

#[test]
fn a_first_line_with_no_usable_version_from_the_start_is_one_skipped_count() {
	assert_eq!(
		read(true, "{\"time\":1,\"event\":\"connect\"}\n"),
		[
			r#"{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"no_usable_version","lines":1}"#
		]
	);
}
