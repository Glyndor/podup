//! What the log holds and what it never holds.

mod support;

use std::time::{Duration, Instant};

use support::{status, Filter, Upstream, OK, WAIT};

const CANARIES: &[u8] = b"POST /CANPATH?q=CANQUERY HTTP/1.1\r\nHost: www.example.com\r\nX-C: CANHEADER\r\nContent-Length: 7\r\n\r\nCANBODY";

const GOOD: &[u8] = b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";

const DENY: &str = "deny a.x prefix=/CANPATH\n";

/// The line of the refusal of the canary request under `extra`.
fn line_under(extra: &str) -> String {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &format!("{DENY}{extra}"));
	assert_eq!(status(&filter.send(CANARIES)), 403);
	assert_eq!(upstream.connections(), 0);
	filter.line("\"event\":\"refused\"")
}

#[test]
fn nothing_of_the_request_is_written_by_default() {
	let line = line_under("");
	assert!(!line.contains("CAN"), "{line}");
}

#[test]
fn a_path_is_written_only_when_asked_and_without_its_query() {
	let line = line_under("log-fields path\n");
	assert!(line.contains("\"path\":\"/CANPATH\""), "{line}");
	for secret in ["CANQUERY", "CANHEADER", "CANBODY"] {
		assert!(!line.contains(secret), "{line}");
	}
}

#[cfg(unix)]
#[test]
fn log_off_writes_nothing() {
	let upstream = Upstream::start(OK);
	let mut filter = Filter::start(upstream.port, &format!("{DENY}log off\n"));
	assert_eq!(status(&filter.send(CANARIES)), 403);
	// Once the program has stopped, its output is final, so nothing can still arrive.
	filter.stop();
	assert!(filter.lines_to_end().is_empty());
}

#[test]
fn log_all_writes_the_requests_that_passed() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "log all\n");
	assert_eq!(status(&filter.send(CANARIES)), 200);
	let line = filter.line("\"event\":\"request\"");
	assert!(line.contains("\"status\":200,"), "{line}");
	assert!(!line.contains("CAN"), "{line}");
}

/// Sends `GOOD` until the filter refuses for want of a log, when the log is closed.
fn saturate(filter: &Filter) {
	let end = Instant::now() + WAIT;
	while status(&filter.send(GOOD)) != 503 {
		assert!(Instant::now() < end, "still admitting");
		std::thread::sleep(Duration::from_millis(100));
	}
}

/// Sends refused requests until the open but unread log is full and the filter refuses.
fn fill_stuck(filter: &Filter) {
	let end = Instant::now() + WAIT;
	while status(&filter.send(CANARIES)) != 503 {
		assert!(Instant::now() < end, "the log never got stuck");
	}
}

#[test]
fn log_failure_stop_refuses_when_nobody_reads() {
	let upstream = Upstream::start(OK);
	// `log all` so that every request writes a line: the filter finds its log broken when it tries to write one.
	let filter = Filter::start_unread(upstream.port, "log all\nlog-failure stop\n");
	saturate(&filter);
	let before = upstream.connections();
	assert_eq!(status(&filter.send(GOOD)), 503);
	assert_eq!(upstream.connections(), before);
}

#[test]
fn a_stuck_log_admits_again_once_somebody_reads_it() {
	let upstream = Upstream::start(OK);
	let extra = format!("{DENY}log-failure stop\n");
	let mut filter = Filter::start_stuck(upstream.port, &extra);
	fill_stuck(&filter);
	filter.read_now();
	let end = Instant::now() + WAIT;
	while status(&filter.send(GOOD)) != 200 {
		assert!(Instant::now() < end, "still refusing");
		std::thread::sleep(Duration::from_millis(100));
	}
}

#[cfg(unix)]
#[test]
fn a_stuck_log_does_not_stop_the_stop() {
	let upstream = Upstream::start(OK);
	let extra = format!("{DENY}log-failure stop\n");
	let mut filter = Filter::start_stuck(upstream.port, &extra);
	fill_stuck(&filter);
	// The stopped line shares the stuck queue and is not asserted here: whether it is kept is an open question.
	assert_eq!(filter.stop(), Some(0));
}

/// Asserts that `line` is one JSON object on one line: the strings close, the escapes are valid, and no raw control
/// byte is left in it.
#[cfg(unix)]
fn assert_one_json_object(line: &str) {
	let bytes = line.as_bytes();
	assert!(
		bytes.first() == Some(&b'{') && bytes.last() == Some(&b'}'),
		"{line}"
	);
	assert!(bytes.iter().all(|&b| b >= 0x20), "{line:?}");
	let (mut depth, mut in_str, mut escaped) = (0i32, false, false);
	for &b in bytes {
		if in_str {
			if escaped {
				assert!(b"\"\\/bfnrtu".contains(&b), "{line}");
				escaped = false;
			} else if b == b'\\' {
				escaped = true;
			} else if b == b'"' {
				in_str = false;
			}
		} else {
			match b {
				b'"' => in_str = true,
				b'{' | b'[' => depth += 1,
				b'}' | b']' => depth -= 1,
				_ => {}
			}
		}
		assert!(depth >= 0, "{line}");
	}
	assert!(!in_str && !escaped && depth == 0, "{line}");
}

#[cfg(unix)]
#[test]
fn hostile_bytes_in_the_path_give_one_record_that_parses() {
	// Each target and Host value with the status it gets: a raw quote or backslash is not a valid target, so the head
	// parser refuses it (400) before the deny rule runs; the encoded forms reach the deny rule (403). The Host value is
	// logged once the head parses, so a quote in it reaches the record even when the host check refuses it.
	let hostile = [
		("/CANPATH/%22quoted%22", "www.example.com", 403),
		("/CANPATH/\"raw\"", "www.example.com", 400),
		("/CANPATH/back%5Cslash", "www.example.com", 403),
		("/CANPATH/a\\b", "www.example.com", 400),
		("/CANPATH/ctl%01%7F", "www.example.com", 403),
		("/CANPATH/crlf%0D%0AX-Injected:%201", "www.example.com", 403),
		(
			"/CANPATH/%C3%A9%E2%82%AC%F0%9F%98%80",
			"www.example.com",
			403,
		),
		("/CANPATH", "\"quoted\".example.com", 400),
		("/CANPATH", "back\\slash.example.com", 400),
		("/CANPATH", "ctl\u{1}.example.com", 400),
		("/CANPATH", "caf\u{e9}.example.com", 400),
	];
	for (path, host, want) in hostile {
		let upstream = Upstream::start(OK);
		let mut filter = Filter::start(upstream.port, &format!("{DENY}log-fields host,path\n"));
		let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nX-C: a\"b\\c\r\n\r\n");
		assert_eq!(
			status(&filter.send(request.as_bytes())),
			want,
			"{path} {host:?}"
		);
		// Only a stopped program has a final output, so exactly one record is counted after the stop (stop sends TERM, which Windows lacks).
		filter.stop();
		let records: Vec<String> = filter
			.lines_to_end()
			.into_iter()
			.filter(|line| line.contains("\"event\":\"refused\""))
			.collect();
		assert_eq!(records.len(), 1, "{path}");
		assert_one_json_object(&records[0]);
	}
}

#[test]
fn a_rate_refusal_names_the_method_host_and_path() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(
		upstream.port,
		"limit rate 1/h\nlog refused\nlog-fields method,host,path\n",
	);
	assert_eq!(status(&filter.send(GOOD)), 200);
	let refused = b"GET /refused-path HTTP/1.1\r\nHost: www.example.com\r\n\r\n";
	assert_eq!(status(&filter.send(refused)), 429);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.rate\",\"status\":429,"),
		"{line}"
	);
	assert!(line.contains("\"method\":\"GET\""), "{line}");
	assert!(line.contains("\"host\":\"www.example.com\""), "{line}");
	assert!(line.contains("\"path\":\"/refused-path\""), "{line}");
	assert_eq!(upstream.connections(), 1);
}

#[test]
fn authorization_cookie_and_query_never_reach_the_log() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &format!("{DENY}log-fields path\n"));
	let request = "POST /CANPATH?q=CANQUERY HTTP/1.1\r\nHost: www.example.com\r\nAuthorization: Bearer CANAUTH\r\nCookie: s=CANCOOKIE\r\nContent-Length: 0\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 403);
	let line = filter.line("\"event\":\"refused\"");
	for secret in ["CANAUTH", "CANCOOKIE", "CANQUERY"] {
		assert!(!line.contains(secret), "{line}");
	}
}
