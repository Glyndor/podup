//! The body limit against the running program: a body of exactly the limit reaches the upstream whole, and one byte
//! more is refused, with either framing.

mod support;

use support::{status, Filter, Upstream, OK};

const LIMIT: &str = "limit body-bytes 5\n";

fn post(framing: &str, body: &str) -> Vec<u8> {
	format!("POST / HTTP/1.1\r\nHost: www.example.com\r\n{framing}\r\n{body}").into_bytes()
}

#[test]
fn a_length_body_of_exactly_the_limit_reaches_the_upstream_whole() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, LIMIT);
	let got = filter.send(&post("Content-Length: 5\r\n", "hello"));
	assert_eq!(status(&got), 200);
	assert!(upstream.received().ends_with(b"hello"));
}

#[test]
fn a_length_body_one_byte_over_the_limit_is_refused_before_any_connection() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, LIMIT);
	let got = filter.send(&post("Content-Length: 6\r\n", "hellox"));
	assert_eq!(status(&got), 413);
	assert_eq!(upstream.connections(), 0);
	assert!(upstream.received().is_empty());
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.body\",\"status\":413,"),
		"{line}"
	);
}

#[test]
fn a_chunked_body_of_exactly_the_limit_reaches_the_upstream_whole() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, LIMIT);
	let got = filter.send(&post(
		"Transfer-Encoding: chunked\r\n",
		"5\r\nhello\r\n0\r\n\r\n",
	));
	assert_eq!(status(&got), 200);
	assert!(upstream.received().ends_with(b"5\r\nhello\r\n0\r\n\r\n"));
}

#[test]
fn a_chunked_body_one_byte_over_the_limit_is_refused() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, LIMIT);
	let got = filter.send(&post(
		"Transfer-Encoding: chunked\r\n",
		"6\r\nhellox\r\n0\r\n\r\n",
	));
	assert_eq!(status(&got), 413);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.body\",\"status\":413,"),
		"{line}"
	);
}
