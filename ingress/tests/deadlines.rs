//! The limits in time and number, against the running program.

mod support;

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use support::{free_port, status, Filter, Upstream, OK};

const GOOD: &[u8] = b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";

/// Sends `request`, and checks the status and the rule of the refusal.
fn refused(filter: &Filter, request: &[u8], want: u16, rule: &str) {
	assert_eq!(status(&filter.send(request)), want);
	let line = filter.line("\"event\":\"refused\"");
	let named = format!("\"rule\":\"{rule}\",\"status\":{want},");
	assert!(line.contains(&named), "{line}");
}

#[test]
fn half_a_head() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit head-secs 1\n");
	refused(&filter, b"GET / HT", 408, "limit.head-time");
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn a_head_may_take_long_when_the_limit_is_off() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit head-secs off\n");
	let mut stream = filter.connect();
	let (first, second) = GOOD.split_at(8);
	stream.write_all(first).expect("sent");
	std::thread::sleep(Duration::from_secs(2));
	stream.write_all(second).expect("sent");
	let mut got = Vec::new();
	let _ = stream.read_to_end(&mut got);
	assert_eq!(status(&got), 200);
}

#[test]
fn a_whole_request_has_a_limit_over_the_head_too() {
	let upstream = Upstream::start(OK);
	let extra = "limit request-secs 1\nlimit head-secs off\n";
	let filter = Filter::start(upstream.port, extra);
	refused(&filter, b"GET / HT", 408, "limit.body-time");
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn a_body_that_stops() {
	let upstream = Upstream::start(b"");
	let filter = Filter::start(upstream.port, "limit body-idle-secs 1\n");
	let request = b"POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 5\r\n\r\nab";
	refused(&filter, request, 408, "limit.body-time");
	assert!(upstream.received().ends_with(b"ab"));
}

#[test]
fn an_upstream_that_says_nothing() {
	let upstream = Upstream::start(b"");
	let filter = Filter::start(upstream.port, "limit upstream-secs 1\n");
	refused(&filter, GOOD, 504, "upstream.timeout");
}

#[test]
fn an_upstream_that_is_not_there() {
	let filter = Filter::start(free_port(), "");
	refused(&filter, GOOD, 503, "upstream.unreachable");
}

#[test]
fn an_answer_framed_two_ways() {
	let upstream = Upstream::start(
		b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n",
	);
	let filter = Filter::start(upstream.port, "");
	refused(&filter, GOOD, 502, "upstream.invalid");
}

#[test]
fn one_connection_at_a_time() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit connections 1\n");
	let mut held = filter.connect();
	held.write_all(b"GET / HT").expect("sent");
	// The seat is taken when the connection is accepted, and accepts are judged in order: no wait is needed.
	refused(&filter, GOOD, 503, "limit.connections");
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn one_request_an_hour() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit rate 1/h\n");
	assert_eq!(status(&filter.send(GOOD)), 200);
	refused(&filter, GOOD, 429, "limit.rate");
	assert_eq!(upstream.connections(), 1);
}

#[test]
fn an_idle_connection_spends_no_rate() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit rate 1/h\n");
	let _idle = filter.connect();
	assert_eq!(status(&filter.send(GOOD)), 200);
	assert_eq!(upstream.connections(), 1);
}

#[test]
fn a_half_head_spends_no_rate_and_is_closed_by_its_timeout() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit head-secs 1\nlimit rate 1/h\n");
	refused(&filter, b"GET / HT", 408, "limit.head-time");
	assert_eq!(status(&filter.send(GOOD)), 200);
	assert_eq!(upstream.connections(), 1);
}

#[test]
fn a_chunked_body_over_the_limit_is_never_closed() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit body-bytes 4\n");
	let request = b"POST / HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabcde\r\n0\r\n\r\n";
	refused(&filter, request, 413, "limit.body");
	// The upstream has finished once every connection it took has ended, so what it received is final.
	upstream.wait_for(1);
	let seen = String::from_utf8(upstream.received()).expect("text");
	assert!(!seen.contains("abcde"), "{seen}");
	assert!(!seen.contains("\r\n0\r\n"), "{seen}");
}

#[test]
fn a_head_that_keeps_coming_is_refused_at_its_limit() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit head-secs 1\n");
	let mut stream = filter.connect();
	// The head completes only with the last part, which is sent after the one-second limit has passed.
	for part in [
		&b"GET "[..],
		b"/ HT",
		b"TP/1.1\r\nHost: www.example.com\r\n\r\n",
	] {
		std::thread::sleep(Duration::from_millis(500));
		let _ = stream.write_all(part);
	}
	let mut got = Vec::new();
	let _ = stream.read_to_end(&mut got);
	assert_eq!(status(&got), 408);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.head-time\",\"status\":408,"),
		"{line}"
	);
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn an_upstream_that_hangs_up_gives_no_answer() {
	let upstream = Upstream::hangup();
	let filter = Filter::start(upstream.port, "");
	refused(&filter, GOOD, 502, "upstream.invalid");
	upstream.wait_for(1);
}

#[test]
fn a_response_body_that_stops_ends_at_the_idle_limit_with_no_second_head() {
	let upstream = Upstream::start(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n");
	let filter = Filter::start(upstream.port, "limit response-idle-secs 1\n");
	let got = filter.send(GOOD);
	assert_eq!(
		got,
		b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n".to_vec()
	);
	upstream.wait_for(1);
}

#[test]
fn an_answer_that_comes_before_the_upload_ends_stops_the_upload() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let mut stream = filter.connect();
	let head = b"POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 1000\r\n\r\nabc";
	stream.write_all(head).expect("sent");
	let mut got = Vec::new();
	let _ = stream.read_to_end(&mut got);
	assert_eq!(status(&got), 200);
	assert!(got.ends_with(b"ok"), "{got:?}");
	upstream.wait_for(1);
}

#[test]
fn expect_continue_is_answered_before_the_upstream_replies() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let request = b"POST / HTTP/1.1\r\nHost: www.example.com\r\nExpect: 100-continue\r\nContent-Length: 3\r\n\r\nabc";
	let got = filter.send(request);
	assert!(
		got.starts_with(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n"),
		"{}",
		String::from_utf8_lossy(&got)
	);
}

#[test]
fn expect_continue_without_a_body_gets_no_interim_answer() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let request = b"GET / HTTP/1.1\r\nHost: www.example.com\r\nExpect: 100-continue\r\n\r\n";
	let got = filter.send(request);
	assert!(
		got.starts_with(b"HTTP/1.1 200 OK\r\n"),
		"{}",
		String::from_utf8_lossy(&got)
	);
}

#[cfg(unix)]
#[test]
fn a_stop_with_a_request_in_flight_cuts_it_after_the_drain() {
	let upstream = Upstream::start(b"");
	let mut filter = Filter::start(upstream.port, "");
	let mut stream = filter.connect();
	stream.write_all(GOOD).expect("sent");
	assert_eq!(filter.stop(), Some(0));
	let lines = filter.lines_to_end();
	let stopped = lines
		.iter()
		.find(|line| line.contains("\"event\":\"stopped\""))
		.expect("a stopped line");
	assert!(stopped.contains("\"open\":1"), "{stopped}");
}

#[test]
fn a_client_that_leaves_before_its_refusal_does_not_stop_the_filter() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	{
		let mut stream = filter.connect();
		let _ = stream.write_all(b"GET / HTTP/1.1\r\n\r\n");
	}
	assert_eq!(status(&filter.send(GOOD)), 200);
}

#[test]
fn a_client_that_keeps_sending_after_the_answer_is_let_go_at_the_linger_limit() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let mut stream = filter.connect();
	stream.write_all(GOOD).expect("sent");
	let _ = stream.write_all(&[b'x'; 70_000]);
	let started = std::time::Instant::now();
	let mut got = Vec::new();
	let _ = stream.read_to_end(&mut got);
	assert_eq!(status(&got), 200);
	assert!(
		started.elapsed() < Duration::from_secs(5),
		"{:?}",
		started.elapsed()
	);
}

#[test]
fn a_response_body_that_stops_short_is_left_short() {
	let upstream = Upstream::start(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc");
	let filter = Filter::start(upstream.port, "limit response-idle-secs 1\n");
	let got = filter.send(GOOD);
	assert_eq!(
		got,
		b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nabc".to_vec()
	);
}

#[test]
fn a_head_that_never_ends_is_refused_at_the_hard_cap_even_with_its_limit_off() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit head-bytes off\n");
	let mut stream = filter.connect();
	stream.write_all(b"GET / HTTP/1.1\r\nX: ").expect("sent");
	// The filter stops reading at its cap and closes, so the rest of the write fails and is ignored.
	let _ = stream.write_all(&vec![b'a'; 2 * 1024 * 1024]);
	let mut got = Vec::new();
	let _ = stream.read_to_end(&mut got);
	assert_eq!(status(&got), 431);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.head\",\"status\":431,"),
		"{line}"
	);
	assert_eq!(upstream.connections(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn a_connect_that_gets_no_answer_is_a_timeout_not_a_refusal() {
	// The accept queue of the blocked listener is full, so the filter's SYN gets no answer and `connect-secs` ends it.
	let blocked = support::full_backlog();
	let filter = Filter::start_at("127.0.0.1", blocked.port, "limit connect-secs 1\n");
	refused(&filter, GOOD, 504, "upstream.timeout");
}

#[test]
fn a_response_that_trickles_is_cut_at_response_secs_and_logged_once() {
	let upstream = Upstream::trickle(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\n");
	let filter = Filter::start(upstream.port, "limit response-secs 2\n");
	let started = Instant::now();
	let got = filter.send(GOOD);
	let took = started.elapsed();
	assert_eq!(status(&got), 200);
	assert_eq!(got.windows(8).filter(|w| *w == b"HTTP/1.1").count(), 1);
	assert!(
		took >= Duration::from_millis(1500) && took < Duration::from_secs(8),
		"{took:?}"
	);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.response-secs\",\"status\":200,"),
		"{line}"
	);
}

#[test]
fn a_response_that_trickles_runs_on_when_response_secs_is_off() {
	let upstream = Upstream::trickle(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\n");
	let filter = Filter::start(upstream.port, "limit response-secs off\n");
	let mut stream = filter.connect();
	stream
		.set_read_timeout(Some(Duration::from_millis(300)))
		.expect("a timeout");
	stream.write_all(GOOD).expect("sent");
	let started = Instant::now();
	let mut bytes = 0usize;
	let mut chunk = [0u8; 4096];
	while started.elapsed() < Duration::from_secs(3) {
		match stream.read(&mut chunk) {
			Ok(0) => panic!("the response was cut"),
			Ok(read) => bytes += read,
			Err(_) => {}
		}
	}
	assert!(bytes > 0);
}

#[test]
fn an_upstream_that_says_nothing_is_timed_out_upstream_secs_after_the_last_body_byte() {
	let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bound");
	let port = listener.local_addr().expect("address").port();
	let silent = std::thread::spawn(move || {
		let (_stream, _) = listener.accept().expect("accepted");
		std::thread::sleep(Duration::from_secs(4));
	});
	let filter = Filter::start(port, "limit upstream-secs 1\n");
	let mut client = filter.connect();
	client
		.write_all(b"POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 6\r\n\r\nabc")
		.expect("sent");
	std::thread::sleep(Duration::from_millis(600));
	client.write_all(b"def").expect("sent");
	let last_byte = Instant::now();
	let mut answer = Vec::new();
	let _ = client.read_to_end(&mut answer);
	let waited = last_byte.elapsed();
	assert_eq!(status(&answer), 504);
	assert!(
		waited >= Duration::from_millis(800),
		"answered after {waited:?}"
	);
	assert!(
		waited < Duration::from_millis(2500),
		"answered after {waited:?}"
	);
	let _ = silent.join();
}
