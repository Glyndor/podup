//! Refusals answered at the same time: past the cap on answers in progress, a refused client gets no bytes.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Instant;

use support::{status, Filter, Upstream, OK, WAIT};

const GOOD: &[u8] = b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";

#[test]
fn a_refusal_past_the_cap_on_answers_is_closed_unanswered() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit connections 1\n");
	let _held = filter.connect();
	let mut refused: Vec<TcpStream> = (0..65).map(|_| filter.connect()).collect();
	let (mut answered, mut silent) = (0, 0);
	for client in refused.iter_mut() {
		let _ = client.write_all(GOOD);
		let mut got = Vec::new();
		let _ = client.read_to_end(&mut got);
		if status(&got) == 503 {
			answered += 1;
		} else if got.is_empty() {
			silent += 1;
		}
	}
	assert_eq!((answered, silent), (64, 1));
}

#[test]
fn one_more_than_the_connection_limit_is_refused_until_a_seat_is_freed() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit connections 2\n");
	let first = filter.connect();
	let _second = filter.connect();
	let mut third = filter.connect();
	let _ = third.write_all(GOOD);
	let mut got = Vec::new();
	let _ = third.read_to_end(&mut got);
	assert_eq!(status(&got), 503);
	assert_eq!(upstream.connections(), 0);
	let line = filter.line("\"event\":\"refused\"");
	assert!(line.contains("\"status\":503,"), "{line}");
	drop(first);
	let until = Instant::now() + WAIT;
	while status(&filter.send(GOOD)) != 200 {
		assert!(Instant::now() < until, "the freed seat was never taken");
		std::thread::yield_now();
	}
}
