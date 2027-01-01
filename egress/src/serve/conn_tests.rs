use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;

use super::{fixed, forward, proxy, Outcome, Shared};
use crate::rules::FixedForward;
use crate::serve::testkit::{listener, pair, quick, rules, Fake};

/// The answer of a tunnel that opened.
const ESTABLISHED: &[u8] = b"HTTP/1.1 200 Connection established\r\n\r\n";

/// Waits for a step of a test, failing the test if it takes longer than ten seconds.
pub(super) async fn within<F: Future>(wait: F) -> F::Output {
	tokio::time::timeout(Duration::from_secs(10), wait)
		.await
		.expect("the step finished in time")
}

/// Starts the proxy on one end of a connected pair and gives back the other end, the shared state and the task.
pub(super) async fn start(
	rules_body: &str,
	fake: Fake,
) -> (TcpStream, Arc<Shared<Fake>>, JoinHandle<Outcome>) {
	let (far, mut near) = pair().await;
	let shared = Arc::new(Shared {
		rules: rules(rules_body),
		outside: fake,
		limits: quick(),
	});
	let task_shared = Arc::clone(&shared);
	let task = tokio::spawn(async move { proxy(&task_shared, &mut near).await });
	(far, shared, task)
}

/// Reads to the end of the stream, or to the first read error, and returns what it got.
pub(super) async fn read_all(stream: &mut TcpStream) -> Vec<u8> {
	let mut bytes = Vec::new();
	let mut chunk = [0u8; 1024];
	loop {
		match stream.read(&mut chunk).await {
			Ok(0) | Err(_) => return bytes,
			Ok(read) => bytes.extend_from_slice(&chunk[..read]),
		}
	}
}

/// Reads one head, byte by byte, up to and including its blank line.
pub(super) async fn read_head_of(stream: &mut TcpStream) -> String {
	let mut bytes = Vec::new();
	while !bytes.ends_with(b"\r\n\r\n") {
		let mut one = [0u8; 1];
		let read = stream.read(&mut one).await.expect("the head is read");
		assert!(read == 1, "the head ended before its blank line");
		bytes.push(one[0]);
	}
	String::from_utf8(bytes).expect("the head is text")
}

/// A CONNECT head for `example.org:443` whose last header is padded with `a`, so that the whole head is `len` bytes.
pub(super) fn padded_connect(len: usize) -> Vec<u8> {
	let start = "CONNECT example.org:443 HTTP/1.1\r\nHost: example.org:443\r\nX-Pad: ";
	let end = "\r\n\r\n";
	let padding = len - start.len() - end.len();
	let mut head = start.as_bytes().to_vec();
	head.extend(std::iter::repeat_n(b'a', padding));
	head.extend_from_slice(end.as_bytes());
	head
}

/// Opens a tunnel through the proxy for `target` and reads its answer.
async fn open_tunnel(client: &mut TcpStream, target: &str) {
	let head = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
	within(client.write_all(head.as_bytes()))
		.await
		.expect("the request is sent");
	let mut answer = vec![0u8; ESTABLISHED.len()];
	within(client.read_exact(&mut answer))
		.await
		.expect("the answer is read");
	assert_eq!(answer, ESTABLISHED.to_vec());
}

#[tokio::test]
async fn a_tunnel_is_opened_and_bytes_pass() {
	let (destination, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", route);
	let (mut client, _shared, task) = start("allow example.org 443\n", fake).await;
	open_tunnel(&mut client, "example.org:443").await;
	let (mut far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	within(client.write_all(b"ping"))
		.await
		.expect("the client writes");
	let mut ping = [0u8; 4];
	within(far.read_exact(&mut ping))
		.await
		.expect("the destination reads");
	assert_eq!(&ping, b"ping");
	within(far.write_all(b"pong"))
		.await
		.expect("the destination writes");
	let mut pong = [0u8; 4];
	within(client.read_exact(&mut pong))
		.await
		.expect("the client reads");
	assert_eq!(&pong, b"pong");
	drop(client);
	drop(far);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "connect");
	assert_eq!(outcome.host, "example.org");
	assert_eq!(outcome.port, 443);
	assert_eq!(outcome.verdict, "allowed");
	assert_eq!(outcome.reason, "closed");
	assert_eq!(
		outcome.address,
		Some(
			"93.184.216.34"
				.parse::<IpAddr>()
				.expect("the address parses")
		)
	);
	assert_eq!((outcome.up, outcome.down), (4, 4));
}

#[tokio::test]
async fn bytes_sent_with_the_head_reach_the_destination() {
	let (destination, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", route);
	let (mut client, _shared, task) = start("allow example.org 443\n", fake).await;
	let head = b"CONNECT example.org:443 HTTP/1.1\r\nHost: example.org:443\r\n\r\nearly";
	within(client.write_all(head))
		.await
		.expect("the request is sent");
	let mut answer = vec![0u8; ESTABLISHED.len()];
	within(client.read_exact(&mut answer))
		.await
		.expect("the answer is read");
	let (mut far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	let mut early = [0u8; 5];
	within(far.read_exact(&mut early))
		.await
		.expect("the destination reads");
	assert_eq!(&early, b"early");
	drop(client);
	drop(far);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.up, 5);
}

#[tokio::test]
async fn a_plain_request_is_sent_on_in_origin_form() {
	let (destination, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:80", route);
	let (mut client, _shared, task) = start("allow example.org 80\n", fake).await;
	let request = b"GET http://example.org/a?b=1 HTTP/1.1\r\nHost: other.example\r\nProxy-Connection: keep-alive\r\n\r\n";
	within(client.write_all(request))
		.await
		.expect("the request is sent");
	let (mut far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	let head = within(read_head_of(&mut far)).await;
	assert!(head.starts_with("GET /a?b=1 HTTP/1.1\r\n"), "got {head:?}");
	let lower = head.to_ascii_lowercase();
	assert!(lower.contains("host: example.org\r\n"), "got {head:?}");
	assert!(lower.contains("connection: close\r\n"), "got {head:?}");
	assert!(!head.contains("other.example"), "got {head:?}");
	assert!(!lower.contains("proxy-connection"), "got {head:?}");
	within(far.write_all(b"HTTP/1.1 204 No Content\r\n\r\n"))
		.await
		.expect("the destination answers");
	drop(far);
	let bytes = within(read_all(&mut client)).await;
	assert_eq!(bytes, b"HTTP/1.1 204 No Content\r\n\r\n".to_vec());
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "http");
	assert_eq!(outcome.verdict, "allowed");
}

#[tokio::test]
async fn a_body_sent_with_the_head_follows_it() {
	let (destination, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:80", route);
	let (mut client, _shared, task) = start("allow example.org 80\n", fake).await;
	let request =
		b"POST http://example.org/x HTTP/1.1\r\nHost: example.org\r\nContent-Length: 4\r\n\r\nbody";
	within(client.write_all(request))
		.await
		.expect("the request is sent");
	let (mut far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	let head = within(read_head_of(&mut far)).await;
	assert!(head.starts_with("POST /x HTTP/1.1\r\n"), "got {head:?}");
	let mut body = [0u8; 4];
	within(far.read_exact(&mut body))
		.await
		.expect("the destination reads the body");
	assert_eq!(&body, b"body");
	drop(client);
	drop(far);
	within(task).await.expect("the task ends");
}

#[tokio::test]
async fn an_address_as_destination_needs_no_lookup() {
	let (destination, route) = listener().await;
	let fake = Fake::default().route("93.184.216.34:443", route);
	let (mut client, shared, task) = start("allow 93.184.216.34 443\n", fake).await;
	open_tunnel(&mut client, "93.184.216.34:443").await;
	let (far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	drop(client);
	drop(far);
	within(task).await.expect("the task ends");
	assert_eq!(shared.outside.lookups(), 0);
}

#[tokio::test]
async fn a_private_rule_reaches_a_private_address() {
	let (destination, route) = listener().await;
	let fake = Fake::default()
		.name("db.internal", &["10.1.2.3"])
		.route("10.1.2.3:5432", route);
	let (mut client, _shared, task) = start("allow db.internal 5432 private\n", fake).await;
	open_tunnel(&mut client, "db.internal:5432").await;
	let (far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	drop(client);
	drop(far);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "allowed");
	assert_eq!(
		outcome.address,
		Some("10.1.2.3".parse::<IpAddr>().expect("the address parses"))
	);
}

#[tokio::test]
async fn a_silent_tunnel_ends_as_idle() {
	let (destination, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", route);
	let (mut client, _shared, task) = start("allow example.org 443\n", fake).await;
	open_tunnel(&mut client, "example.org:443").await;
	let (far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	let started = Instant::now();
	let outcome = within(task).await.expect("the task ends");
	assert!(
		started.elapsed() < Duration::from_secs(5),
		"the idle end took {:?}",
		started.elapsed()
	);
	assert_eq!(outcome.verdict, "allowed");
	assert_eq!(outcome.reason, "idle");
	drop(far);
}

#[tokio::test]
async fn a_forward_passes_bytes() {
	let (destination, route) = listener().await;
	let fake = Fake::default()
		.name("db.example.org", &["93.184.216.35"])
		.route("93.184.216.35:5432", route);
	let shared = Arc::new(Shared {
		rules: rules("forward 5432 db.example.org 5432\n"),
		outside: fake,
		limits: quick(),
	});
	let (mut client, mut near) = pair().await;
	let task_shared = Arc::clone(&shared);
	let task = tokio::spawn(async move {
		let rule = &task_shared.rules.forwards()[0];
		forward(&task_shared, &mut near, rule).await
	});
	within(client.write_all(b"hello"))
		.await
		.expect("the client writes");
	let (mut far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	let mut hello = [0u8; 5];
	within(far.read_exact(&mut hello))
		.await
		.expect("the destination reads");
	assert_eq!(&hello, b"hello");
	drop(client);
	drop(far);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "forward");
	assert_eq!(outcome.host, "db.example.org");
	assert_eq!(outcome.port, 5432);
	assert_eq!(outcome.verdict, "allowed");
	assert_eq!(outcome.up, 5);
}

#[tokio::test]
async fn a_forward_never_reaches_a_private_address() {
	let (_destination, route) = listener().await;
	let fake = Fake::default()
		.name("db.example.org", &["10.1.2.3"])
		.route("10.1.2.3:5432", route);
	let shared = Arc::new(Shared {
		rules: rules("forward 5432 db.example.org 5432\n"),
		outside: fake,
		limits: quick(),
	});
	let (mut client, mut near) = pair().await;
	let task_shared = Arc::clone(&shared);
	let task = tokio::spawn(async move {
		let rule = &task_shared.rules.forwards()[0];
		forward(&task_shared, &mut near, rule).await
	});
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "private");
	assert!(shared.outside.tried().is_empty());
	let bytes = within(read_all(&mut client)).await;
	assert!(bytes.is_empty());
}

#[test]
fn the_line_of_an_outcome() {
	let outcome = Outcome {
		event: "connect",
		host: "example.org".to_string(),
		port: 443,
		verdict: "allowed",
		reason: "closed",
		address: Some("93.184.216.34".parse().expect("the address parses")),
		up: 4,
		down: 4,
	};
	let client: IpAddr = "::ffff:10.0.0.5".parse().expect("the address parses");
	assert_eq!(
        outcome.line(1_700_000_000, client, 3),
        "{\"v\":1,\"time\":1700000000,\"event\":\"connect\",\"client\":\"10.0.0.5\",\"host\":\"example.org\",\"port\":443,\"verdict\":\"allowed\",\"reason\":\"closed\",\"address\":\"93.184.216.34\",\"up\":4,\"down\":4,\"secs\":3}\n"
    );
	let without = Outcome {
		address: None,
		..outcome
	};
	let line = without.line(1_700_000_000, client, 3);
	assert!(!line.contains("\"address\""), "got {line:?}");
}

#[test]
fn the_line_keeps_an_ipv6_client_as_it_is() {
	let outcome = Outcome {
		event: "connect",
		host: "example.org".to_string(),
		port: 443,
		verdict: "allowed",
		reason: "closed",
		address: Some("2001:db8::1".parse().expect("the address parses")),
		up: 0,
		down: 0,
	};
	let client: IpAddr = "2001:db8::5".parse().expect("the address parses");
	let line = outcome.line(1_700_000_000, client, 0);
	assert!(line.contains(r#""client":"2001:db8::5""#), "line: {line}");
	assert!(line.contains(r#""address":"2001:db8::1""#), "line: {line}");
}

#[tokio::test]
async fn a_head_that_arrives_in_two_parts() {
	let (destination, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", route);
	let (mut client, _shared, task) = start("allow example.org 443\n", fake).await;
	within(client.write_all(b"CONNECT exam"))
		.await
		.expect("the first part is sent");
	tokio::time::sleep(Duration::from_millis(30)).await;
	within(client.write_all(b"ple.org:443 HTTP/1.1\r\nHost: example.org:443\r\n\r\n"))
		.await
		.expect("the second part is sent");
	let mut answer = vec![0u8; ESTABLISHED.len()];
	within(client.read_exact(&mut answer))
		.await
		.expect("the answer is read");
	assert_eq!(answer, ESTABLISHED.to_vec());
	let (far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	drop(client);
	drop(far);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "connect");
	assert_eq!(outcome.verdict, "allowed");
}

#[tokio::test]
async fn a_head_of_exactly_the_limit_is_served() {
	let (_destination, route) = listener().await;
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", route);
	let (mut client, _shared, task) = start("allow example.org 443\n", fake).await;
	within(client.write_all(&padded_connect(crate::head::MAX_HEAD)))
		.await
		.expect("the request is sent");
	let mut answer = vec![0u8; ESTABLISHED.len()];
	within(client.read_exact(&mut answer))
		.await
		.expect("the answer is read");
	assert_eq!(answer, ESTABLISHED.to_vec());
	drop(client);
	within(task).await.expect("the task ends");
}

/// A fixed rule with the given addresses, for the destination port `port`.
fn fixed_rule(addresses: &[&str], port: u16) -> FixedForward {
	FixedForward {
		listen: 443,
		name: "a.example".to_string(),
		port,
		addresses: addresses
			.iter()
			.map(|text| text.parse().expect("the test address parses"))
			.collect(),
		private: false,
	}
}

/// Serves one fixed rule on a connection whose far end is already gone, so the tunnel ends as soon as it opens.
async fn run_fixed(rule: &FixedForward, fake: Fake) -> (Outcome, Arc<Shared<Fake>>) {
	let (far, mut near) = pair().await;
	drop(far);
	let shared = Arc::new(Shared {
		rules: rules(""),
		outside: fake,
		limits: quick(),
	});
	let outcome = within(fixed(&shared, &mut near, rule)).await;
	(outcome, shared)
}

#[tokio::test]
async fn a_fixed_rule_with_a_loopback_or_private_address_is_denied_without_a_connect() {
	for address in ["127.0.0.1", "10.0.0.5"] {
		let rule = fixed_rule(&[address], 443);
		let (outcome, shared) = run_fixed(&rule, Fake::default()).await;
		assert_eq!(outcome.verdict, "denied", "{address}");
		assert!(
			shared.outside.tried().is_empty(),
			"no connect for {address}"
		);
	}
}

#[tokio::test]
async fn addresses_that_all_refuse_at_connect_time_are_failed_not_denied() {
	let rule = fixed_rule(&["203.0.113.7"], 443);
	let (outcome, shared) = run_fixed(&rule, Fake::default()).await;
	assert_eq!(outcome.verdict, "failed");
	assert_eq!(shared.outside.tried().len(), 1);
}

#[tokio::test]
async fn the_second_address_is_used_when_the_first_refuses() {
	let (listener, accepting) = listener().await;
	let accept = tokio::spawn(async move { listener.accept().await.is_ok() });
	let fake = Fake::default().route("198.51.100.1:443", accepting);
	let rule = fixed_rule(&["203.0.113.7", "198.51.100.1"], 443);
	let (outcome, shared) = run_fixed(&rule, fake).await;
	assert_eq!(outcome.verdict, "allowed");
	assert_eq!(
		outcome.address,
		Some("198.51.100.1".parse().expect("the test address parses"))
	);
	assert_eq!(
		shared.outside.tried().len(),
		2,
		"both addresses are tried in order"
	);
	assert!(accept.await.expect("the accept task ends"));
}
