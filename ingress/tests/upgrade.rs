//! Upgrades against the running program.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use support::{status, Filter, Upstream, OK};

const SWITCH: &[u8] =
	b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n";
const ASK: &str = "GET /ws HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n";
const ALLOW: &str = "upgrade allow websocket /ws\n";
const SWITCHED: &[u8] =
	b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n";

/// The answer to `ASK` followed by `early`, read until `until` shows up or the filter closes.
fn talk(filter: &Filter, early: &[u8], until: &str) -> String {
	let mut stream = filter.connect();
	let mut request = ASK.as_bytes().to_vec();
	request.extend_from_slice(early);
	stream.write_all(&request).expect("sent");
	let mut got = Vec::new();
	let mut chunk = [0u8; 4096];
	while !String::from_utf8_lossy(&got).contains(until) {
		match stream.read(&mut chunk) {
			Ok(0) | Err(_) => break,
			Ok(read) => got.extend_from_slice(chunk.get(..read).unwrap_or_default()),
		}
	}
	String::from_utf8_lossy(&got).into_owned()
}

fn rule_of(filter: &Filter) -> String {
	filter.line("\"event\":\"refused\"")
}

#[test]
fn refused_until_allowed() {
	let upstream = Upstream::echo(SWITCH);
	let filter = Filter::start(upstream.port, "");
	assert_eq!(status(&filter.send(ASK.as_bytes())), 403);
	assert!(rule_of(&filter).contains("\"rule\":\"upgrade.refused\",\"status\":403,"));
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn bytes_sent_early_arrive_after_the_switch() {
	let upstream = Upstream::echo(SWITCH);
	let filter = Filter::start(upstream.port, ALLOW);
	let got = talk(&filter, b"early", "early");
	assert!(got.starts_with("HTTP/1.1 101 "), "{got}");
	assert!(got.ends_with("\r\n\r\nearly"), "{got}");
}

#[test]
fn too_many_bytes_ahead_of_the_switch() {
	let upstream = Upstream::echo(SWITCH);
	let filter = Filter::start(upstream.port, ALLOW);
	let got = talk(&filter, &[b'x'; 8192], "\r\n\r\n");
	assert!(got.starts_with("HTTP/1.1 400 "), "{got}");
	assert!(rule_of(&filter).contains("\"rule\":\"core.malformed\",\"status\":400,"));
	upstream.wait_for(1);
	assert!(!upstream.received().windows(8).any(|w| w == b"xxxxxxxx"));
}

#[test]
fn a_switch_to_something_else() {
	let upstream = Upstream::start(b"HTTP/1.1 101 X\r\nUpgrade: h2c\r\n\r\n");
	let filter = Filter::start(upstream.port, ALLOW);
	assert_eq!(status(talk(&filter, b"", "\r\n\r\n").as_bytes()), 502);
	assert!(rule_of(&filter).contains("\"rule\":\"upstream.invalid\",\"status\":502,"));
}

#[test]
fn an_upstream_may_decline() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, ALLOW);
	let got = talk(&filter, b"", "\r\n\r\nok");
	assert!(got.starts_with("HTTP/1.1 200 "), "{got}");
}

/// Reads until the filter closes the connection; gives what came and how long it took.
fn read_to_close(stream: &mut TcpStream) -> (Vec<u8>, Duration) {
	let started = Instant::now();
	let mut got = Vec::new();
	let _ = stream.read_to_end(&mut got);
	(got, started.elapsed())
}

#[test]
fn an_upgrade_ends_at_its_maximum_age_whatever_the_client_keeps_sending() {
	let upstream = Upstream::start(SWITCH);
	let filter = Filter::start(upstream.port, &format!("{ALLOW}limit upgrade-max-secs 1\n"));
	let mut stream = filter.connect();
	stream.write_all(ASK.as_bytes()).expect("sent");
	let mut sender = stream.try_clone().expect("cloned");
	std::thread::spawn(move || {
		while sender.write_all(b"x").is_ok() {
			std::thread::sleep(Duration::from_millis(100));
		}
	});
	let (got, took) = read_to_close(&mut stream);
	assert_eq!(
		got,
		b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n"
			.to_vec()
	);
	assert!(took < Duration::from_secs(5), "{took:?}");
	upstream.wait_for(1);
}

#[test]
fn an_upgrade_with_no_bytes_ends_at_its_idle_limit() {
	let upstream = Upstream::start(SWITCH);
	let filter = Filter::start(
		upstream.port,
		&format!("{ALLOW}limit upgrade-idle-secs 1\n"),
	);
	let mut stream = filter.connect();
	stream.write_all(ASK.as_bytes()).expect("sent");
	let (got, took) = read_to_close(&mut stream);
	assert_eq!(got, SWITCHED.to_vec());
	assert!(took < Duration::from_secs(5), "{took:?}");
	upstream.wait_for(1);
}

#[test]
fn an_upgrade_to_an_unlisted_host_never_reaches_the_upstream() {
	let upstream = Upstream::echo(SWITCH);
	let filter = Filter::start(upstream.port, ALLOW);
	let request = ASK.replace("Host: www.example.com", "Host: evil.test");
	assert_eq!(status(&filter.send(request.as_bytes())), 421);
	assert!(rule_of(&filter).contains("\"rule\":\"host.unlisted\",\"status\":421,"));
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn an_upgraded_connection_is_not_cut_by_response_secs() {
	let upstream = Upstream::echo(SWITCH);
	let filter = Filter::start(upstream.port, &format!("{ALLOW}limit response-secs 1\n"));
	let mut stream = filter.connect();
	stream.write_all(ASK.as_bytes()).expect("sent");
	let mut got = Vec::new();
	let mut chunk = [0u8; 256];
	while !got.ends_with(b"\r\n\r\n") {
		let read = stream.read(&mut chunk).expect("the switch");
		got.extend_from_slice(&chunk[..read]);
	}
	std::thread::sleep(Duration::from_millis(2200));
	stream.write_all(b"ping").expect("sent");
	let mut echoed = [0u8; 4];
	stream
		.read_exact(&mut echoed)
		.expect("the relay still runs");
	assert_eq!(&echoed, b"ping");
}

#[test]
fn an_upgrade_the_client_dribbles_into_is_cut_at_the_request_deadline() {
	let upstream = Upstream::start(b"");
	let filter = Filter::start(upstream.port, &format!("{ALLOW}limit request-secs 1\n"));
	let mut stream = filter.connect();
	stream.write_all(ASK.as_bytes()).expect("sent");
	let mut sender = stream.try_clone().expect("cloned");
	std::thread::spawn(move || {
		while sender.write_all(b"x").is_ok() {
			std::thread::sleep(Duration::from_millis(100));
		}
	});
	let (got, took) = read_to_close(&mut stream);
	assert_eq!(status(&got), 408);
	assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn an_upgrade_the_upstream_never_answers_is_504_within_the_limit() {
	let upstream = Upstream::start(b"");
	let filter = Filter::start(upstream.port, &format!("{ALLOW}limit upstream-secs 1\n"));
	let mut stream = filter.connect();
	stream.write_all(ASK.as_bytes()).expect("sent");
	let (got, took) = read_to_close(&mut stream);
	assert_eq!(status(&got), 504);
	assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn an_upgrade_answered_in_time_outlives_request_secs() {
	let upstream = Upstream::echo(SWITCH);
	let filter = Filter::start(upstream.port, &format!("{ALLOW}limit request-secs 1\n"));
	let mut stream = filter.connect();
	stream.write_all(ASK.as_bytes()).expect("sent");
	let mut got = Vec::new();
	let mut chunk = [0u8; 256];
	while !got.ends_with(b"\r\n\r\n") {
		let read = stream.read(&mut chunk).expect("the switch");
		got.extend_from_slice(&chunk[..read]);
	}
	std::thread::sleep(Duration::from_millis(2200));
	stream.write_all(b"ping").expect("sent");
	let mut echoed = [0u8; 4];
	stream
		.read_exact(&mut echoed)
		.expect("the relay still runs");
	assert_eq!(&echoed, b"ping");
}

#[test]
fn an_upgrade_to_a_dot_segment_with_a_trailing_tab_is_refused_before_the_upstream() {
	let upstream = Upstream::echo(SWITCH);
	let filter = Filter::start(upstream.port, ALLOW);
	let request = ASK.replace("GET /ws HTTP/1.1", "GET /ws/..%09/admin HTTP/1.1");
	assert_eq!(status(&filter.send(request.as_bytes())), 403);
	assert_eq!(upstream.connections(), 0);
}
