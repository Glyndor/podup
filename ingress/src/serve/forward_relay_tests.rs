//! What a switch of protocols holds before the 101, and an answer that arrives before the request body is all sent.

use super::tests::{pair, refused_by};
use super::*;

use crate::request::testkit::{head, policy};

const SWITCH_REQUEST: &str =
	"GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n";
const SWITCHING: &[u8] =
	b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n";

#[tokio::test]
async fn an_upgrade_that_sends_exactly_the_hold_before_the_101_is_switched() {
	let policy = policy("limit upgrade-hold-bytes 8\nlimit upgrade-idle-secs 5\n");
	let request = head(SWITCH_REQUEST);
	let (mut client_peer, mut client) = pair().await;
	let (mut upstream_peer, mut upstream) = pair().await;
	// Half came with the head and half is read while the upstream has not answered yet.
	client_peer.write_all(b"efgh").await.unwrap();
	let upgrading = ["websocket".to_string()];
	let switching = switch(
		&mut client,
		&mut upstream,
		&request,
		b"abcd",
		&upgrading,
		&policy.limits,
		None,
	);
	let answering = async move {
		tokio::time::sleep(Duration::from_millis(200)).await;
		upstream_peer.write_all(SWITCHING).await.unwrap();
		let mut got = [0u8; 8];
		upstream_peer.read_exact(&mut got).await.unwrap();
		drop(upstream_peer);
		drop(client_peer);
		got
	};
	let (switched, got) = tokio::join!(switching, answering);
	assert!(matches!(switched, Ok(101)), "{switched:?}");
	assert_eq!(&got, b"abcdefgh");
}

#[tokio::test]
async fn an_upgrade_that_sends_one_byte_over_the_hold_is_not_switched() {
	let policy = policy("limit upgrade-hold-bytes 8\nlimit upstream-secs 2\n");
	let request = head(SWITCH_REQUEST);
	let (mut client_peer, mut client) = pair().await;
	let (mut upstream_peer, mut upstream) = pair().await;
	client_peer.write_all(b"i").await.unwrap();
	let got = switch(
		&mut client,
		&mut upstream,
		&request,
		b"abcdefgh",
		&["websocket".to_string()],
		&policy.limits,
		None,
	)
	.await;
	assert_eq!(refused_by(got), ("core.malformed".to_string(), 400));
	drop(upstream);
	let mut seen = Vec::new();
	upstream_peer.read_to_end(&mut seen).await.unwrap();
	assert!(seen.is_empty(), "the upstream was sent {seen:?}");
}

/// An upstream that answers 413 while the body is still on its way, then shuts its
/// writing side and keeps reading the rest, has its answer relayed.
#[tokio::test]
async fn an_answer_sent_before_the_whole_body_reaches_the_client() {
	// A write the upstream no longer takes leaves the answer to be read.
	assert!(body_failed(BodyError::Sink).is_none());

	let policy = policy("");
	let (client_peer, mut client) = pair().await;
	let (mut upstream_peer, mut upstream) = pair().await;
	let request = head("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 67108864\r\n\r\n");
	let (mut from_relay, mut to_relay) = client_peer.into_split();
	let sending = tokio::spawn(async move {
		let chunk = vec![b'x'; 64 << 10];
		while to_relay.write_all(&chunk).await.is_ok() {}
	});
	let refusing = tokio::spawn(async move {
		let mut some = [0u8; 4096];
		upstream_peer.read_exact(&mut some).await.unwrap();
		upstream_peer
			.write_all(b"HTTP/1.1 413 Content Too Large\r\nContent-Length: 0\r\n\r\n")
			.await
			.unwrap();
		upstream_peer.shutdown().await.unwrap();
		// Reads and throws away the rest of the body, with the socket open, as a server does.
		let mut rest = [0u8; 64 << 10];
		while matches!(upstream_peer.read(&mut rest).await, Ok(n) if n > 0) {}
	});
	let got = tokio::time::timeout(
		Duration::from_secs(10),
		exchange(
			&mut client,
			&mut upstream,
			&request,
			b"",
			&policy.limits,
			None,
		),
	)
	.await
	.expect("the exchange did not end");
	assert!(matches!(got, Ok(413)), "{got:?}");
	drop(upstream);
	refusing.await.unwrap();
	let mut status = [0u8; 12];
	from_relay.read_exact(&mut status).await.unwrap();
	assert_eq!(&status, b"HTTP/1.1 413");
	sending.abort();
}

/// An upstream that answers 413 and closes while the body is still on its way has its
/// answer relayed on Linux only, where the system keeps what was received for the peer to read.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_answer_sent_before_an_abrupt_close_reaches_the_client() {
	// A write the upstream no longer takes leaves the answer to be read.
	assert!(body_failed(BodyError::Sink).is_none());

	let policy = policy("");
	let (client_peer, mut client) = pair().await;
	let (mut upstream_peer, mut upstream) = pair().await;
	let request = head("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 67108864\r\n\r\n");
	let (mut from_relay, mut to_relay) = client_peer.into_split();
	let sending = tokio::spawn(async move {
		let chunk = vec![b'x'; 64 << 10];
		while to_relay.write_all(&chunk).await.is_ok() {}
	});
	let refusing = tokio::spawn(async move {
		let mut some = [0u8; 4096];
		upstream_peer.read_exact(&mut some).await.unwrap();
		upstream_peer
			.write_all(b"HTTP/1.1 413 Content Too Large\r\nContent-Length: 0\r\n\r\n")
			.await
			.unwrap();
	});
	let got = tokio::time::timeout(
		Duration::from_secs(10),
		exchange(
			&mut client,
			&mut upstream,
			&request,
			b"",
			&policy.limits,
			None,
		),
	)
	.await
	.expect("the exchange did not end");
	assert!(matches!(got, Ok(413)), "{got:?}");
	refusing.await.unwrap();
	let mut status = [0u8; 12];
	from_relay.read_exact(&mut status).await.unwrap();
	assert_eq!(&status, b"HTTP/1.1 413");
	sending.abort();
}
