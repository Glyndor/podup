use super::*;

use crate::serve::resolve::tests::fake;

use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use podup_wire::host::Host;
use tokio::net::TcpListener;

use crate::request::testkit::{head, policy};

/// A policy whose upstream is the name `app.test` on `port`.
fn named(port: u16, extra: &str) -> Policy {
	let mut policy = policy(extra);
	policy.upstream = (Host::Name("app.test".to_string()), port);
	policy
}

/// A port with nothing listening on it.
async fn closed_port() -> u16 {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	listener.local_addr().unwrap().port()
}

/// A port with a listener that accepts every connection and keeps it open.
async fn open_port() -> u16 {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let port = listener.local_addr().unwrap().port();
	tokio::spawn(async move {
		loop {
			let _ = listener.accept().await;
		}
	});
	port
}

fn refusal_of(got: Result<TcpStream, Failed>) -> (String, u16) {
	match got {
		Err(Failed::Refused(refusal)) => (refusal.rule, refusal.status),
		_ => panic!("expected a refusal"),
	}
}

#[tokio::test]
async fn concurrent_requests_cause_one_lookup() {
	let port = open_port().await;
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::from_millis(100));
	let policy = Arc::new(named(port, ""));
	let tasks: Vec<_> = (0..8)
		.map(|_| {
			let (policy, resolver) = (Arc::clone(&policy), Arc::clone(&resolver));
			tokio::spawn(async move { connect(&policy, &resolver, b"").await.is_ok() })
		})
		.collect();
	for task in tasks {
		assert!(task.await.unwrap());
	}
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
	assert_eq!(counts.peak.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_second_request_inside_the_ttl_causes_no_lookup() {
	let port = open_port().await;
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::ZERO);
	let policy = named(port, "");
	assert!(connect(&policy, &resolver, b"").await.is_ok());
	assert!(connect(&policy, &resolver, b"").await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn after_a_failed_connect_the_next_request_looks_the_name_up_again() {
	let port = closed_port().await;
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::ZERO);
	let policy = named(port, "");
	let (rule, status) = refusal_of(connect(&policy, &resolver, b"").await);
	assert_eq!((rule.as_str(), status), ("upstream.unreachable", 503));
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
	let _ = connect(&policy, &resolver, b"").await;
	assert_eq!(counts.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn an_unresolvable_name_answers_503_within_connect_secs_and_one_lookup_is_in_flight() {
	let (resolver, counts) = fake(None, Duration::from_millis(100));
	let policy = Arc::new(named(closed_port().await, "limit connect-secs 1\n"));
	let started = Instant::now();
	let tasks: Vec<_> = (0..8)
		.map(|_| {
			let (policy, resolver) = (Arc::clone(&policy), Arc::clone(&resolver));
			tokio::spawn(async move { refusal_of(connect(&policy, &resolver, b"").await) })
		})
		.collect();
	for task in tasks {
		assert_eq!(
			task.await.unwrap(),
			("upstream.unreachable".to_string(), 503)
		);
	}
	assert!(
		started.elapsed() < Duration::from_secs(1),
		"{:?}",
		started.elapsed()
	);
	assert_eq!(counts.peak.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_lookup_that_outlives_the_request_is_not_repeated_by_the_next_one() {
	// The lookup outlives both deadlines by a clear margin, so the second request's own deadline comes first.
	let (resolver, counts) = fake(Some(Ipv4Addr::LOCALHOST.into()), Duration::from_secs(3));
	let policy = named(open_port().await, "limit connect-secs 1\n");
	let (rule, status) = refusal_of(connect(&policy, &resolver, b"").await);
	assert_eq!((rule.as_str(), status), ("upstream.timeout", 504));
	let (rule, status) = refusal_of(connect(&policy, &resolver, b"").await);
	assert_eq!((rule.as_str(), status), ("upstream.timeout", 504));
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
	assert_eq!(counts.peak.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_ip_address_upstream_never_touches_the_resolver() {
	let port = open_port().await;
	let (resolver, counts) = fake(None, Duration::ZERO);
	let mut policy = policy("");
	policy.upstream = (Host::Address(Ipv4Addr::LOCALHOST.into()), port);
	assert!(connect(&policy, &resolver, b"").await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 0);
}

/// The status and rule of an exchange or switch that was refused.
fn refused_by(got: Result<u16, Failed>) -> (String, u16) {
	match got {
		Err(Failed::Refused(refusal)) => (refusal.rule, refusal.status),
		other => panic!("expected a refusal, got {other:?}"),
	}
}

/// A connected pair on loopback: the test holds the first stream, the code under test gets the second.
async fn pair() -> (TcpStream, TcpStream) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	let (held, accepted) = tokio::join!(TcpStream::connect(address), listener.accept());
	(held.unwrap(), accepted.unwrap().0)
}

#[tokio::test]
async fn an_upstream_that_resets_before_the_head_is_written_answers_502() {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let port = listener.local_addr().unwrap().port();
	tokio::spawn(async move {
		if let Ok((stream, _)) = listener.accept().await {
			drop(stream);
		}
	});
	let mut policy = policy("");
	policy.upstream = (Host::Address(Ipv4Addr::LOCALHOST.into()), port);
	let head = vec![b'x'; 8 << 20];
	// The 502 is the answer on every platform, but the moment it is found depends on the kernel: a write to a peer
	// that has gone is refused at once on Linux, and on Windows the first chunks are accepted into the socket buffer
	// and the reset shows at the first read. Either way the upstream's refusal is `invalid`, so the test takes the
	// first of the two.
	let answer = match connect(&policy, &Resolver::system(), &head).await {
		Err(Failed::Refused(refusal)) => (refusal.rule, refusal.status),
		Ok(mut upstream) => match read_response(&mut upstream, None, &[], None).await {
			Err(Failed::Refused(refusal)) => (refusal.rule, refusal.status),
			_ => panic!("the reset was not seen at the first read"),
		},
		Err(_) => panic!("the head was not refused as an upstream failure"),
	};
	assert_eq!(answer, ("upstream.invalid".to_string(), 502));
}

#[tokio::test]
async fn an_address_upstream_that_refuses_the_connection_is_503() {
	let mut policy = policy("");
	policy.upstream = (
		Host::Address(Ipv4Addr::LOCALHOST.into()),
		closed_port().await,
	);
	let got = connect(&policy, &Resolver::system(), b"").await;
	assert_eq!(refusal_of(got), ("upstream.unreachable".to_string(), 503));
}

#[tokio::test]
async fn an_ordinary_request_answered_with_a_switch_is_upstream_invalid() {
	let policy = policy("");
	let (_client_peer, mut client) = pair().await;
	let (mut upstream_peer, mut upstream) = pair().await;
	upstream_peer
		.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n")
		.await
		.unwrap();
	let request = head("GET / HTTP/1.1\r\nHost: a\r\n\r\n");
	let got = exchange(
		&mut client,
		&mut upstream,
		&request,
		b"",
		&policy.limits,
		None,
	)
	.await;
	assert_eq!(refused_by(got), ("upstream.invalid".to_string(), 502));
}

#[tokio::test]
async fn an_allowed_upgrade_whose_upstream_stays_silent_is_504() {
	let policy = policy("upgrade allow websocket /ws\nlimit upstream-secs 1\n");
	let request =
		head("GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n");
	let (_client_peer, mut client) = pair().await;
	let (_upstream_peer, mut upstream) = pair().await;
	let got = switch(
		&mut client,
		&mut upstream,
		&request,
		b"",
		&["websocket".to_string()],
		&policy.limits,
		None,
	)
	.await;
	assert_eq!(refused_by(got), ("upstream.timeout".to_string(), 504));
}

#[tokio::test]
async fn a_client_that_leaves_mid_body_gets_no_answer_and_the_exchange_is_gone() {
	let policy = policy("");
	let (mut client_peer, mut client) = pair().await;
	let (_upstream_peer, mut upstream) = pair().await;
	let request = head("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 100\r\n\r\n");
	client_peer.write_all(b"0123456789").await.unwrap();
	drop(client_peer);
	let got = exchange(
		&mut client,
		&mut upstream,
		&request,
		b"",
		&policy.limits,
		None,
	)
	.await;
	assert!(matches!(got, Err(Failed::Gone)), "{got:?}");
}

#[tokio::test]
async fn a_body_that_stalls_past_the_request_deadline_is_408() {
	let policy = policy("");
	let (_client_peer, mut client) = pair().await;
	let (_upstream_peer, mut upstream) = pair().await;
	let request = head("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 100\r\n\r\n");
	let deadline = Some(Instant::now() + Duration::from_millis(100));
	let got = exchange(
		&mut client,
		&mut upstream,
		&request,
		b"",
		&policy.limits,
		deadline,
	)
	.await;
	assert_eq!(refused_by(got), ("limit.body-time".to_string(), 408));
}

#[tokio::test]
async fn a_client_that_leaves_during_the_response_still_gets_the_upstream_status() {
	let policy = policy("");
	let (client_peer, mut client) = pair().await;
	let (mut upstream_peer, mut upstream) = pair().await;
	upstream_peer
		.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\n")
		.await
		.unwrap();
	// The upstream closes after its head, so the body copy ends at once instead of waiting out `response-idle-secs`.
	drop(upstream_peer);
	drop(client_peer);
	let request = head("GET / HTTP/1.1\r\nHost: a\r\n\r\n");
	let got = exchange(
		&mut client,
		&mut upstream,
		&request,
		b"",
		&policy.limits,
		None,
	)
	.await;
	assert!(matches!(got, Ok(200)), "{got:?}");
}
