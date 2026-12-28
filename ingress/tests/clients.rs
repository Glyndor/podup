//! The limits per client against the running program.

mod support;

use std::io::{Read, Write};

use support::{status, Filter, Upstream, OK};

const PROXIED: &str = "trusted-proxy 127.0.0.1\nlimit client-rate 1/h\n";

/// The status of a request whose `X-Forwarded-For` is `client`, with `headers` after it.
fn from(filter: &Filter, client: &str, headers: &str) -> u16 {
	let request = format!(
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-For: {client}\r\n{headers}\r\n"
	);
	status(&filter.send(request.as_bytes()))
}

#[test]
fn behind_a_proxy_each_client_has_its_rate() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, PROXIED);
	assert_eq!(from(&filter, "1.1.1.1", ""), 200);
	assert_eq!(from(&filter, "1.1.1.1", ""), 429);
	let line = filter.line("\"event\":\"refused\"");
	assert!(line.contains("\"rule\":\"limit.client-rate\",\"status\":429,"));
	assert_eq!(from(&filter, "2.2.2.2", ""), 200);
	assert_eq!(upstream.connections(), 2);
}

#[test]
fn without_a_declared_proxy_the_header_is_not_believed() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit client-rate 1/h\n");
	assert_eq!(from(&filter, "1.1.1.1", ""), 200);
	assert_eq!(from(&filter, "2.2.2.2", ""), 429);
	assert_eq!(upstream.connections(), 1);
}

#[test]
fn a_malformed_request_is_charged_too() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, PROXIED);
	let both = "Content-Length: 1\r\nTransfer-Encoding: chunked\r\n";
	assert_eq!(from(&filter, "6.6.6.6", both), 400);
	assert_eq!(from(&filter, "6.6.6.6", ""), 429);
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn a_request_refused_for_want_of_a_client_seat_spends_no_global_rate() {
	let upstream = Upstream::start(b"");
	let filter = Filter::start(
		upstream.port,
		"trusted-proxy 127.0.0.1\nlimit client-connections 1\nlimit rate 1/h\nlimit burst 2\nlimit upstream-secs 2\n",
	);
	let mut held = filter.connect();
	let head = "GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-For: 1.1.1.1\r\n\r\n";
	held.write_all(head.as_bytes()).expect("sent");
	assert_eq!(from(&filter, "1.1.1.1", ""), 429);
	// The burst of two has one charge left, because the refused request took none: the next client passes the gate
	// and waits on the upstream, which never answers.
	assert_eq!(from(&filter, "2.2.2.2", ""), 504);
	let line = filter.line("\"event\":\"refused\"");
	assert!(line.contains("\"rule\":\"limit.client-connections\",\"status\":429,"));
	let mut got = Vec::new();
	let _ = held.read_to_end(&mut got);
	assert_eq!(status(&got), 504);
}

#[test]
fn one_client_holds_one_connection() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit client-connections 1\n");
	let mut held = filter.connect();
	held.write_all(b"GET / HT").expect("sent");
	assert_eq!(from(&filter, "1.1.1.1", ""), 429);
	let line = filter.line("\"event\":\"refused\"");
	assert!(line.contains("\"rule\":\"limit.client-connections\",\"status\":429,"));
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn a_full_client_table_refuses_a_new_client_by_default() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(
		upstream.port,
		"trusted-proxy 127.0.0.1\nlimit client-table 16\nlimit client-rate 1/h\n",
	);
	for n in 1..=16 {
		assert_eq!(from(&filter, &format!("10.0.0.{n}"), ""), 200);
	}
	assert_eq!(from(&filter, "10.0.0.17", ""), 503);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.client-table\",\"status\":503,"),
		"{line}"
	);
	assert_eq!(upstream.connections(), 16);
}

#[test]
fn a_full_client_table_admits_a_new_client_untracked_when_asked() {
	let upstream = Upstream::start(OK);
	let extra = "trusted-proxy 127.0.0.1\nlimit client-table 16\nlimit client-rate 1/h\nclient-table-full allow\n";
	let filter = Filter::start(upstream.port, extra);
	for n in 1..=17 {
		assert_eq!(from(&filter, &format!("10.0.0.{n}"), ""), 200);
	}
	assert_eq!(upstream.connections(), 17);
}

#[test]
fn an_idle_connection_spends_no_client_rate() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit client-rate 1/h\n");
	let _idle = filter.connect();
	assert_eq!(from(&filter, "1.1.1.1", ""), 200);
	assert_eq!(upstream.connections(), 1);
}

#[test]
fn behind_a_proxy_a_second_connection_is_refused_until_the_first_ends() {
	let upstream = Upstream::start(b"");
	let filter = Filter::start(
		upstream.port,
		"trusted-proxy 127.0.0.1\nlimit client-connections 1\nlimit upstream-secs 2\n",
	);
	let mut held = filter.connect();
	let head = "GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-For: 1.1.1.1\r\n\r\n";
	held.write_all(head.as_bytes()).expect("sent");
	assert_eq!(from(&filter, "1.1.1.1", ""), 429);
	let mut got = Vec::new();
	let _ = held.read_to_end(&mut got);
	assert_eq!(status(&got), 504);
	// The seat goes when the connection ends, which is after the filter has read away what the client still sends.
	drop(held);
	let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
	while from(&filter, "1.1.1.1", "") == 429 {
		assert!(
			std::time::Instant::now() < until,
			"the client was never admitted again"
		);
		std::thread::sleep(std::time::Duration::from_millis(50));
	}
}

#[test]
fn a_client_refused_by_its_own_rate_spends_no_shared_rate() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(
		upstream.port,
		"trusted-proxy 127.0.0.1\nlimit rate 2/h\nlimit burst 2\nlimit client-rate 1/h\nlimit client-burst 1\n",
	);
	assert_eq!(from(&filter, "1.1.1.1", ""), 200);
	for _ in 0..4 {
		assert_eq!(from(&filter, "1.1.1.1", ""), 429);
	}
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.client-rate\",\"status\":429,"),
		"{line}"
	);
	// The four refused requests spent no shared permit, so one of the two is still there for the next client.
	assert_eq!(from(&filter, "2.2.2.2", ""), 200);
	assert_eq!(upstream.connections(), 2);
}

#[test]
fn a_client_over_its_own_seats_is_refused_before_a_shared_seat_is_taken() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(
		upstream.port,
		"limit connections 1\nlimit client-connections 1\n",
	);
	let mut held = filter.connect();
	held.write_all(b"GET / HT").expect("sent");
	assert_eq!(from(&filter, "1.1.1.1", ""), 429);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.client-connections\",\"status\":429,"),
		"{line}"
	);
	assert_eq!(upstream.connections(), 0);
}
