use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;

use super::tests::{padded_connect, read_all, start, within};
use super::{forward, Shared};
use crate::serve::testkit::{pair, quick, rules, Fake};

/// A request that no rule allows: the answer is the 403 of the proxy.
const FORBIDDEN: &[u8] =
	b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";

/// A head that is valid and asks for a tunnel to `example.org` on port 443.
const TUNNEL: &[u8] = b"CONNECT example.org:443 HTTP/1.1\r\nHost: example.org:443\r\n\r\n";

#[tokio::test]
async fn a_destination_no_rule_allows() {
	let (mut client, shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(b"CONNECT other.example:443 HTTP/1.1\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 403 Forbidden\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "connect");
	assert_eq!(outcome.host, "other.example");
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "rule");
	assert_eq!(shared.outside.lookups(), 0);
}

#[tokio::test]
async fn the_port_is_part_of_the_rule() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(b"CONNECT example.org:8443 HTTP/1.1\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 403 Forbidden\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "rule");
}

#[tokio::test]
async fn a_name_that_resolves_to_a_private_address() {
	let fake = Fake::default().name("example.org", &["10.1.2.3"]);
	let (mut client, shared, task) = start("allow example.org 443\n", fake).await;
	within(client.write_all(TUNNEL))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 403 Forbidden\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "private");
	assert!(shared.outside.tried().is_empty());
}

#[tokio::test]
async fn a_loopback_address_as_destination() {
	let (mut client, _shared, task) = start("allow 127.0.0.1 443\n", Fake::default()).await;
	within(client.write_all(b"CONNECT 127.0.0.1:443 HTTP/1.1\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 403 Forbidden\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "loopback");
}

#[tokio::test]
async fn a_name_that_does_not_resolve() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(TUNNEL))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 502 Bad Gateway\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "failed");
	assert_eq!(outcome.reason, "lookup");
}

#[tokio::test]
async fn a_destination_that_refuses() {
	let fake = Fake::default().name("example.org", &["93.184.216.34"]);
	let (mut client, _shared, task) = start("allow example.org 443\n", fake).await;
	within(client.write_all(TUNNEL))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 502 Bad Gateway\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "failed");
	assert_eq!(outcome.reason, "connect");
}

#[tokio::test]
async fn a_lookup_that_is_too_slow() {
	let fake = Fake::default()
		.name("example.org", &["93.184.216.34"])
		.slow_lookup(Duration::from_secs(2));
	let (mut client, _shared, task) = start("allow example.org 443\n", fake).await;
	within(client.write_all(TUNNEL))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 504 Gateway Timeout\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "failed");
	assert_eq!(outcome.reason, "lookup_timeout");
}

#[tokio::test]
async fn a_request_that_is_not_for_a_proxy() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(b"GET / HTTP/1.1\r\nHost: example.org\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 400 Bad Request\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "none");
	assert_eq!(outcome.verdict, "failed");
	assert_eq!(outcome.reason, "not_proxy");
}

#[tokio::test]
async fn bytes_that_are_not_http() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(b"\x16\x03\x01\x02\x00\r\n\r\n"))
		.await
		.expect("the request is sent");
	let _ = within(read_all(&mut client)).await;
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "none");
	assert!(!outcome.reason.is_empty());
}

#[tokio::test]
async fn a_head_that_is_too_long() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	let mut payload = b"GET http://example.org/".to_vec();
	payload.extend(std::iter::repeat_n(b'a', 9000));
	let writer = tokio::spawn(async move {
		let _ = client.write_all(&payload).await;
		client
	});
	let outcome = within(task).await.expect("the task ends");
	let mut client = within(writer).await.expect("the writer ends");
	assert_eq!(outcome.event, "none");
	assert_eq!(outcome.reason, "too_large");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.is_empty() || bytes.starts_with(b"HTTP/1.1 431 Request Header Fields Too Large"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
}

#[tokio::test]
async fn a_client_that_says_nothing() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	let started = Instant::now();
	let outcome = within(task).await.expect("the task ends");
	assert!(
		started.elapsed() < Duration::from_secs(3),
		"the task took {:?}",
		started.elapsed()
	);
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 408 Request Timeout\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	assert_eq!(outcome.reason, "head_timeout");
}

#[tokio::test]
async fn a_head_that_never_ends() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(b"CONNECT exam"))
		.await
		.expect("the request is sent");
	let outcome = within(task).await.expect("the task ends");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 408 Request Timeout\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	assert_eq!(outcome.reason, "head_timeout");
}

#[tokio::test]
async fn a_head_sent_one_byte_at_a_time_slower_than_the_limit() {
	let (client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	let writer = tokio::spawn(async move {
		let mut client = client;
		for byte in TUNNEL.iter().copied() {
			if client.write_all(&[byte]).await.is_err() {
				break;
			}
			tokio::time::sleep(Duration::from_millis(25)).await;
		}
		client
	});
	let outcome = within(task).await.expect("the task ends");
	let _client = within(writer).await.expect("the writer ends");
	assert_eq!(outcome.reason, "head_timeout");
}

#[tokio::test]
async fn a_client_that_leaves_before_asking() {
	let (client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	drop(client);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "none");
	assert_eq!(outcome.reason, "closed");
}

#[tokio::test]
async fn every_answer_closes_the_connection() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(b"CONNECT other.example:443 HTTP/1.1\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert_eq!(bytes, FORBIDDEN.to_vec());
	within(task).await.expect("the task ends");
}

#[tokio::test]
async fn a_forward_whose_name_does_not_resolve() {
	let shared = Arc::new(Shared {
		rules: rules("forward 5432 db.example.org 5432\n"),
		outside: Fake::default(),
		limits: quick(),
	});
	let (mut client, mut near) = pair().await;
	let outcome = within(forward(&shared, &mut near, &shared.rules.forwards()[0])).await;
	drop(near);
	assert_eq!(outcome.event, "forward");
	assert_eq!(outcome.verdict, "failed");
	assert_eq!(outcome.reason, "lookup");
	assert_eq!(outcome.address, None);
	assert!(within(read_all(&mut client)).await.is_empty());
}

#[tokio::test]
async fn a_forward_whose_destination_refuses() {
	let fake = Fake::default().name("db.example.org", &["93.184.216.35"]);
	let shared = Arc::new(Shared {
		rules: rules("forward 5432 db.example.org 5432\n"),
		outside: fake,
		limits: quick(),
	});
	let (mut client, mut near) = pair().await;
	let outcome = within(forward(&shared, &mut near, &shared.rules.forwards()[0])).await;
	drop(near);
	assert_eq!(outcome.verdict, "failed");
	assert_eq!(outcome.reason, "connect");
	assert_eq!(outcome.address, None);
	assert!(within(read_all(&mut client)).await.is_empty());
}

#[tokio::test]
async fn a_plain_request_no_rule_allows() {
	let (mut client, shared, task) = start("allow example.org 80\n", Fake::default()).await;
	within(client.write_all(b"GET http://other.example/ HTTP/1.1\r\nHost: other.example\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 403 Forbidden\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "http");
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "rule");
	assert_eq!(shared.outside.lookups(), 0);
}

#[tokio::test]
async fn a_plain_request_to_a_name_with_a_private_address() {
	let fake = Fake::default().name("example.org", &["10.1.2.3"]);
	let (mut client, shared, task) = start("allow example.org 80\n", fake).await;
	within(client.write_all(b"GET http://example.org/ HTTP/1.1\r\nHost: example.org\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 403 Forbidden\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "http");
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "private");
	assert!(shared.outside.tried().is_empty());
}

#[tokio::test]
async fn a_private_literal_without_the_private_rule() {
	let (mut client, shared, task) = start("allow 10.1.2.3 443\n", Fake::default()).await;
	within(client.write_all(b"CONNECT 10.1.2.3:443 HTTP/1.1\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert!(
		bytes.starts_with(b"HTTP/1.1 403 Forbidden\r\n"),
		"got {:?}",
		String::from_utf8_lossy(&bytes)
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.reason, "private");
	assert_eq!(shared.outside.lookups(), 0);
	assert!(shared.outside.tried().is_empty());
}

#[tokio::test]
async fn a_client_that_leaves_in_the_middle_of_the_head() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(b"CONNECT exam"))
		.await
		.expect("the request is sent");
	drop(client);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "none");
	assert_eq!(outcome.reason, "closed");
}

#[tokio::test]
async fn bytes_that_are_not_http_get_a_400() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	within(client.write_all(b"\x16\x03\x01\x02\x00\r\n\r\n"))
		.await
		.expect("the request is sent");
	let bytes = within(read_all(&mut client)).await;
	assert_eq!(
		bytes,
		b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n".to_vec()
	);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "none");
	assert_eq!(outcome.verdict, "failed");
}

#[tokio::test]
async fn a_head_one_byte_over_the_limit_is_too_large() {
	let (mut client, _shared, task) = start("allow example.org 443\n", Fake::default()).await;
	let _ = within(client.write_all(&padded_connect(crate::head::MAX_HEAD + 1))).await;
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.event, "none");
	assert_eq!(outcome.reason, "too_large");
}
