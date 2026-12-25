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
