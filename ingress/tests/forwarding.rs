//! Forwarding headers and the body framing against the running program: what the upstream receives, and what a late
//! or early answer does to the body.

mod support;

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use support::{status, Filter, Upstream, OK};

#[test]
fn forged_forwarded_headers_from_a_trusted_proxy_do_not_arrive_and_pass_keeps_the_host() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(
		upstream.port,
		"trusted-proxy 127.0.0.1\nunlisted-host pass\n",
	);
	let request = "GET / HTTP/1.1\r\nHost: WWW.Example.COM:8443\r\nForwarded: for=9.9.9.9\r\nX-Forwarded-Host: evil.test\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let seen = String::from_utf8(upstream.received()).expect("text");
	assert!(!seen.contains("Forwarded:"), "{seen}");
	assert!(!seen.contains("evil.test"), "{seen}");
	assert!(seen.contains("\r\nHost: www.example.com\r\n"), "{seen}");
	assert_eq!(seen.matches("X-Forwarded-Host").count(), 1, "{seen}");
}

#[test]
fn the_bytes_after_a_closing_chunk_never_reach_the_upstream() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let request = b"POST / HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\nGET /smuggled HTTP/1.1\r\nHost: www.example.com\r\n\r\n";
	let _ = filter.send(request);
	upstream.wait_for(1);
	let seen = upstream.received();
	assert!(
		!seen.windows(8).any(|w| w == b"smuggled"),
		"{:?}",
		String::from_utf8_lossy(&seen)
	);
}

#[test]
fn an_upstream_answer_before_the_body_ends_is_relayed_and_the_rest_is_not_sent() {
	let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bound");
	let port = listener.local_addr().expect("address").port();
	let upstream = std::thread::spawn(move || {
		let (mut stream, _) = listener.accept().expect("accepted");
		let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
		let mut got = Vec::new();
		let mut byte = [0u8; 1];
		while !got.ends_with(b"\r\n\r\n") {
			match stream.read(&mut byte) {
				Ok(1) => got.push(byte[0]),
				_ => break,
			}
		}
		let _ = stream.write_all(b"HTTP/1.1 413 Content Too Large\r\nContent-Length: 0\r\n\r\n");
		let mut rest = Vec::new();
		let _ = stream.read_to_end(&mut rest);
		rest
	});
	let filter = Filter::start(port, "");
	let mut client = filter.connect();
	client
		.write_all(b"POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 10\r\n\r\nabc")
		.expect("sent");
	std::thread::sleep(Duration::from_millis(300));
	let _ = client.write_all(b"defghij");
	let mut answer = Vec::new();
	let _ = client.read_to_end(&mut answer);
	assert_eq!(status(&answer), 413);
	let rest = upstream.join().expect("the upstream thread ends");
	assert!(
		!rest.windows(7).any(|w| w == b"defghij"),
		"{:?}",
		String::from_utf8_lossy(&rest)
	);
}

#[test]
fn a_lowercase_head_is_framed_as_a_head_and_its_answer_is_not_held_for_a_body() {
	let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bound");
	let port = listener.local_addr().expect("address").port();
	std::thread::spawn(move || {
		let (mut stream, _) = listener.accept().expect("accepted");
		let mut request = [0u8; 512];
		let _ = stream.read(&mut request);
		let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n");
		std::thread::sleep(Duration::from_secs(4));
	});
	let filter = Filter::start(port, "");
	let mut client = filter.connect();
	client
		.write_all(b"head / HTTP/1.1\r\nHost: www.example.com\r\n\r\n")
		.expect("sent");
	let started = Instant::now();
	let mut got = Vec::new();
	let mut chunk = [0u8; 256];
	while !got.windows(4).any(|w| w == b"\r\n\r\n") {
		match client.read(&mut chunk) {
			Ok(0) | Err(_) => break,
			Ok(n) => got.extend_from_slice(&chunk[..n]),
		}
	}
	assert!(
		started.elapsed() < Duration::from_secs(3),
		"answered after {:?}",
		started.elapsed()
	);
	assert_eq!(status(&got), 200);
}

#[test]
fn a_trusted_proxy_sending_two_forwarded_proto_headers_is_refused() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "trusted-proxy 127.0.0.1\n");
	let request = "GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-Proto: http\r\nX-Forwarded-Proto: https\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 400);
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn a_trusted_proxy_scheme_list_reaches_the_upstream_as_one_value() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "trusted-proxy 127.0.0.1\n");
	let request =
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-Proto: http, https\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let seen = String::from_utf8(upstream.received()).expect("text");
	assert_eq!(seen.matches("X-Forwarded-Proto").count(), 1, "{seen}");
	// The first element of the list is the peer's scheme.
	assert!(seen.contains("X-Forwarded-Proto: http\r\n"), "{seen}");
}
