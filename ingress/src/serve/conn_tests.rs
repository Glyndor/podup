use super::*;
use std::net::Ipv4Addr;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::request::testkit::policy;
use crate::serve::testkit::{pair, shared};
use podup_wire::host::Host;
use podup_wire::sink::{Mode, Sink};

/// An upstream that takes one connection, answers, and hands back every byte it got.
async fn upstream() -> (u16, JoinHandle<Vec<u8>>) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let port = listener.local_addr().unwrap().port();
	let task = tokio::spawn(async move {
		let (mut server, _) = listener.accept().await.unwrap();
		let mut got = vec![0; 4096];
		let read = server.read(&mut got).await.unwrap();
		got.truncate(read);
		server
			.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
			.await
			.unwrap();
		let _ = server.read_to_end(&mut got).await;
		got
	});
	(port, task)
}

/// Sends `request` through a connection served under `extra`, and gives the answer.
async fn through(extra: &str, port: u16, request: &str) -> String {
	let state = shared(extra, port);
	let (mut near, mut far, peer) = pair().await;
	let serving = tokio::spawn(async move { serve(&state, &mut far, peer.ip()).await });
	near.write_all(request.as_bytes()).await.unwrap();
	let mut got = String::new();
	near.read_to_string(&mut got).await.unwrap();
	drop(near);
	serving.await.unwrap();
	got
}

#[tokio::test]
async fn a_good_request_is_relayed_and_only_one() {
	let (port, task) = upstream().await;
	let one = "GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";
	let got = through("", port, &format!("{one}{one}")).await;
	assert_eq!(
		got,
		"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
	);
	let seen = String::from_utf8(task.await.unwrap()).unwrap();
	assert_eq!(seen.matches("GET /").count(), 1);
}

#[tokio::test]
async fn a_body_of_a_given_length_ends_the_request() {
	let (port, task) = upstream().await;
	let first = "POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 3\r\n\r\nabc";
	let second = "GET /second HTTP/1.1\r\nHost: www.example.com\r\n\r\n";
	let got = through("", port, &format!("{first}{second}")).await;
	assert_eq!(got.matches("HTTP/1.1 ").count(), 1, "{got}");
	let seen = String::from_utf8(task.await.unwrap()).unwrap();
	assert!(seen.ends_with("\r\n\r\nabc"), "{seen}");
	assert!(!seen.contains("/second"), "{seen}");
}

#[tokio::test]
async fn a_refused_request_never_reaches_the_upstream() {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let port = listener.local_addr().unwrap().port();
	let got = through("", port, "GET / HTTP/1.1\r\nHost: evil.test\r\n\r\n").await;
	assert!(got.starts_with("HTTP/1.1 421 "), "{got}");
	let waiting = tokio::time::timeout(std::time::Duration::from_millis(200), listener.accept());
	assert!(waiting.await.is_err());
}

/// The limits of the default policy.
fn limits() -> Limits {
	crate::request::testkit::policy("").limits
}

/// Feeds `pieces` through `feed` the way `read_head` does. Gives the head if one ends, and the work the searches did:
/// for each read, the buffer's length minus the offset the search started at.
fn feed_pieces(pieces: &[&[u8]], limits: &Limits) -> (Option<Raw>, usize) {
	let mut buffer = Vec::new();
	let mut scanned = 0usize;
	let mut work = 0usize;
	for piece in pieces {
		let (found, from) = match feed(&mut buffer, &mut scanned, piece, limits) {
			Ok(step) => step,
			Err(_) => panic!("the head was refused"),
		};
		work += buffer.len().saturating_sub(from);
		if found.is_some() {
			return (found, work);
		}
	}
	(None, work)
}

#[test]
fn a_head_read_in_two_pieces_ends_where_it_ends_in_one() {
	let limits = limits();
	let heads = [
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-A: 1\r\n\r\n",
		"GET / HTTP/1.1\nHost: www.example.com\nX-A: 1\n\n",
		"GET / HTTP/1.1\nHost: www.example.com\nX-A: 1\n\r\n",
	];
	for head in heads {
		let bytes = head.as_bytes();
		let (whole, _) = feed_pieces(&[bytes], &limits);
		let whole = whole.expect("a whole head");
		assert_eq!(whole.bytes.len(), bytes.len(), "{head:?}");
		for cut in 1..bytes.len() {
			let (split, _) = feed_pieces(&[&bytes[..cut], &bytes[cut..]], &limits);
			assert_eq!(split.as_ref(), Some(&whole), "{head:?} cut at {cut}");
		}
	}
}

#[test]
fn a_head_fed_one_byte_at_a_time_costs_work_linear_in_its_size() {
	let limits = limits();
	let prefix = "GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Pad: ";
	let suffix = "\r\n\r\n";
	let size = 16_384;
	let pad = "a".repeat(size - prefix.len() - suffix.len());
	let head = format!("{prefix}{pad}{suffix}");
	let bytes = head.as_bytes();
	assert_eq!(bytes.len(), size);
	let pieces: Vec<&[u8]> = bytes.chunks(1).collect();
	let (in_one, one_work) = feed_pieces(&[bytes], &limits);
	let (drip, work) = feed_pieces(&pieces, &limits);
	assert!(drip.is_some(), "a whole head");
	assert_eq!(drip, in_one);
	assert!(
		work <= 4 * size,
		"one byte at a time scanned {work} bytes for a head of {size} (one write: {one_work})"
	);
}

/// A filter state whose head time is `head`, and whose upstream is `port` on the loopback.
fn shared_with_head(head: Option<Duration>, port: u16) -> Arc<Shared> {
	let mut policy = policy("");
	policy.limits.head = head;
	policy.upstream = (Host::Address(Ipv4Addr::LOCALHOST.into()), port);
	let (sink, _writer) = Sink::to_mode(std::io::sink(), Mode::Drop);
	Shared::new(policy, sink)
}

/// A head with no empty line is refused `limit.head` (431) once the buffer reaches the policy's head limit, which is read
/// in 8 KiB pieces: the filter stops after the second piece, at 16 KiB, not at the 1 MiB hard cap.
#[test]
fn a_head_is_refused_at_the_policy_limit_not_at_the_hard_cap() {
	let limits = policy("").limits;
	let mut buffer = Vec::new();
	let mut scanned = 0usize;
	let piece = vec![b'a'; 8192];
	let mut reads = 0usize;
	let refusal = loop {
		reads += 1;
		assert!(reads < 1_000, "the head was never refused");
		match feed(&mut buffer, &mut scanned, &piece, &limits) {
			Ok((None, _)) => {}
			Ok((Some(_), _)) => panic!("a head with no end was read whole"),
			Err(Failed::Refused(refusal)) => break refusal,
			Err(_) => panic!("the read failed"),
		}
	};
	assert_eq!(refusal.rule, "limit.head");
	assert_eq!(refusal.status, 431);
	assert_eq!(reads, 2);
	assert_eq!(buffer.len(), 16_384);
	assert!(buffer.len() <= 16_384 + 8192);
}

/// The same through a socket: `read_head` refuses a head that is written in 8 KiB writes and has no empty line.
#[tokio::test]
async fn a_head_written_in_eight_kib_pieces_is_refused_by_read_head() {
	let (mut near, mut far, _) = pair().await;
	let writer = tokio::spawn(async move {
		let head = "GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Pad: ";
		let mut first = vec![b'a'; 8192];
		first[..head.len()].copy_from_slice(head.as_bytes());
		if near.write_all(&first).await.is_err() {
			return;
		}
		loop {
			if near.write_all(&[b'a'; 8192]).await.is_err() {
				return;
			}
		}
	});
	let limits = policy("").limits;
	let Err(Failed::Refused(refusal)) = read_head(&mut far, &limits).await else {
		panic!("the head was not refused");
	};
	writer.abort();
	assert_eq!((refusal.rule.as_str(), refusal.status), ("limit.head", 431));
}

/// A client that sends only the request line and stalls is answered `408` once the head time is up (`limit.head-time`,
/// conn.rs), the connection is closed, and no upstream connection is opened.
#[tokio::test]
async fn a_head_that_stalls_is_answered_408_and_never_reaches_the_upstream() {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let port = listener.local_addr().unwrap().port();
	let state = shared_with_head(Some(Duration::from_millis(50)), port);
	let (mut near, mut far, peer) = pair().await;
	near.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
	let serving = tokio::spawn(async move { serve(&state, &mut far, peer.ip()).await });
	tokio::time::timeout(Duration::from_secs(5), serving)
		.await
		.expect("the connection is closed")
		.unwrap();
	let mut got = String::new();
	near.read_to_string(&mut got).await.unwrap();
	assert!(got.starts_with("HTTP/1.1 408 "), "{got}");
	let waiting = tokio::time::timeout(Duration::from_millis(200), listener.accept());
	assert!(waiting.await.is_err());
}

/// One client drips its head a byte at a time and never ends it. A second client that sends a whole request is answered
/// inside the first client's head time (five seconds here), so a slow head holds up no other connection.
#[tokio::test]
async fn a_client_that_drips_its_head_does_not_hold_up_another_client() {
	let (port, upstream_task) = upstream().await;
	let state = shared_with_head(Some(Duration::from_secs(5)), port);
	let (mut drip_near, mut drip_far, drip_peer) = pair().await;
	let drip_state = state.clone();
	let drip = tokio::spawn(async move { serve(&drip_state, &mut drip_far, drip_peer.ip()).await });
	let feeding = tokio::spawn(async move {
		let start = b"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Drip: ";
		for &byte in start.iter().chain(std::iter::repeat(&b'a')) {
			if drip_near.write_all(&[byte]).await.is_err() {
				break;
			}
			tokio::time::sleep(Duration::from_millis(20)).await;
		}
	});
	let (mut near, mut far, peer) = pair().await;
	let second = tokio::spawn(async move { serve(&state, &mut far, peer.ip()).await });
	near.write_all(b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n")
		.await
		.unwrap();
	let mut got = String::new();
	tokio::time::timeout(Duration::from_secs(3), near.read_to_string(&mut got))
		.await
		.expect("the second client is answered within the first client's head time")
		.unwrap();
	assert!(got.starts_with("HTTP/1.1 200 "), "{got}");
	second.await.unwrap();
	feeding.abort();
	drip.abort();
	upstream_task.abort();
}

/// A peer listed as a trusted proxy that sends `X-Forwarded-For: 203.0.113.9`: the upstream gets the client in the chain
/// and as `X-Real-IP`, with the proxy's own address appended as the last hop, and the client charged is `203.0.113.9`
/// (the same `identify` that conn.rs calls with the trusted nets, the peer and the head), not the proxy.
#[tokio::test]
async fn a_trusted_proxy_names_the_client_in_the_chain_and_the_client_is_charged() {
	let (port, task) = upstream().await;
	let got = through(
		"trusted-proxy 127.0.0.1\n",
		port,
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-For: 203.0.113.9\r\n\r\n",
	)
	.await;
	assert!(got.starts_with("HTTP/1.1 200 "), "{got}");
	let seen = String::from_utf8(task.await.unwrap()).unwrap();
	assert!(
		seen.contains("X-Forwarded-For: 203.0.113.9, 127.0.0.1\r\n"),
		"{seen}"
	);
	assert!(seen.contains("X-Real-IP: 203.0.113.9\r\n"), "{seen}");
	let trusted = policy("trusted-proxy 127.0.0.1\n").trusted;
	let fields = [("X-Forwarded-For".to_string(), b"203.0.113.9".to_vec())];
	let (client, is_trusted) = identify(&trusted, "127.0.0.1".parse().unwrap(), &fields);
	assert_eq!((client, is_trusted), ("203.0.113.9".parse().unwrap(), true));
}
