//! Refusals answered at the same time: past the cap on answers in progress, a refused client gets no bytes.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;

use support::{status, Filter, Upstream, OK};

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
