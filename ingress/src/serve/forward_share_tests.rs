//! The time each address of a name gets, what a name's answer does to the next
//! request, and what an address that never answers is reported as.

use super::*;

use crate::serve::resolve::tests::{fake, fake_with};

use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;

use podup_wire::host::Host;
use tokio::net::TcpListener;

use crate::request::testkit::policy;

/// A policy whose upstream is the name `app.test` on `port`.
fn named(port: u16, extra: &str) -> Policy {
	let mut policy = policy(extra);
	policy.upstream = (Host::Name("app.test".to_string()), port);
	policy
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

/// A listener on `127.0.0.3` whose accept queue is full, so a connect to it gets
/// no answer. The listener and the streams that keep the queue full must live on.
#[cfg(target_os = "linux")]
fn full_accept_queue() -> (std::net::TcpListener, Vec<std::net::TcpStream>) {
	let silent = std::net::TcpListener::bind("127.0.0.3:0").unwrap();
	let target = silent.local_addr().unwrap();
	let mut held = Vec::new();
	while let Ok(stream) = std::net::TcpStream::connect_timeout(&target, Duration::from_millis(200))
	{
		held.push(stream);
		assert!(held.len() < 4096, "the accept queue never filled");
	}
	(silent, held)
}

/// `connect-secs` split over more addresses than it has seconds still leaves each
/// address but the last a share above zero, so none is given up before it is tried.
#[test]
fn a_share_of_a_large_answer_set_is_never_zero() {
	let share = address_share(Some(Duration::from_secs(1)), 1001).expect("a share");
	assert!(share > Duration::ZERO, "{share:?}");
}

/// Two requests inside the life of a name's answer look it up once, though its
/// first address refused the first of them.
#[tokio::test]
async fn a_second_request_to_a_name_that_refused_once_is_not_looked_up_again() {
	let port = open_port().await;
	let (resolver, counts) = fake_with(
		Some(vec![
			Ipv4Addr::new(127, 0, 0, 2).into(),
			Ipv4Addr::LOCALHOST.into(),
		]),
		Duration::ZERO,
	);
	let policy = named(port, "");
	assert!(connect(&policy, &resolver, b"").await.is_ok());
	assert!(connect(&policy, &resolver, b"").await.is_ok());
	assert_eq!(counts.calls.load(Ordering::SeqCst), 1);
}

/// A name whose only address never answers within `connect-secs` is a late
/// upstream, 504, and not an unreachable one.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_name_whose_only_address_never_answers_is_a_timeout_not_unreachable() {
	let (silent, held) = full_accept_queue();
	let port = silent.local_addr().unwrap().port();
	let (resolver, _counts) = fake(Some(Ipv4Addr::new(127, 0, 0, 3).into()), Duration::ZERO);
	let policy = named(port, "limit connect-secs 1\n");
	let (rule, status) = refusal_of(connect(&policy, &resolver, b"").await);
	assert_eq!((rule.as_str(), status), ("upstream.timeout", 504));
	drop(held);
}
